//! Turns source text into symbols. Each language module only says what a node defines.

mod attrs;
mod definition;
mod ecma;
mod go;
mod leading;
mod lines;
mod python;
mod rust;
mod swift;
mod visit;

use crate::{Language, Symbol};
use definition::Definition;
use std::time::{Duration, Instant};
use tree_sitter::{Node, ParseOptions, ParseState, Parser, Point, Range, Tree};
use visit::{Context, is_closure};

/// Far beyond any real file. Hostile input can make a grammar take minutes.
const PARSE_TIMEOUT: Duration = Duration::from_secs(5);

/// Lines this long are written by bundlers, or hold data. A grammar takes hundreds of milliseconds
/// to say that a megabyte of `x();` defines nothing, so it does not get to see them.
pub(crate) const GIANT_LINE_BYTES: usize = 64 << 10;

/// Definitions nested deeper are left out, so that code which visits symbols can recurse.
const MAX_NESTING: usize = 64;

/// The definitions in one source text.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct SourceOutline {
    /// Definitions in source order, nested as written.
    pub symbols: Vec<Symbol>,
    /// The number of lines in the text.
    pub lines: usize,
    /// Some syntax was not understood, or was on a line of 64 KiB or more, so symbols may be
    /// missing.
    pub partial: bool,
}

/// Outlines source text that is already in memory.
///
/// ```
/// use symcut_core::{Language, outline_source};
///
/// let outline = outline_source(Language::Python, "class Cart:\n    def total(self): ...\n");
/// let cart = &outline.symbols[0];
/// assert_eq!(cart.signature, "class Cart");
/// assert_eq!(cart.children[0].signature, "def total(self)");
/// ```
#[must_use]
pub fn outline_source(language: Language, source: &str) -> SourceOutline {
    parse(&mut Parser::new(), language, source).0
}

/// Outlines with a parser that may have been used before, for any language. The tree is
/// `None` for languages without a grammar.
pub(crate) fn parse(
    parser: &mut Parser,
    language: Language,
    source: &str,
) -> (SourceOutline, Option<Tree>) {
    let lines = source.lines().count();
    let Some(grammar) = language.grammar() else {
        let deadline = Instant::now() + PARSE_TIMEOUT;
        let (symbols, partial) = lines::scan(language, source, deadline);
        return (
            SourceOutline {
                symbols,
                lines,
                partial,
            },
            None,
        );
    };
    let readable = readable_ranges(source);
    let tree = match &readable {
        Some(ranges) if ranges.is_empty() => None,
        // No ranges stand for the whole text. They are always set: the parser remembers them.
        _ => parser
            .set_language(&grammar)
            .ok()
            .and_then(|()| {
                let ranges = readable.as_deref().unwrap_or_default();
                parser.set_included_ranges(ranges).ok()
            })
            .and_then(|()| parse_tree(parser, source)),
    };
    let Some(tree) = tree else {
        return (
            SourceOutline {
                symbols: Vec::new(),
                lines,
                partial: true,
            },
            None,
        );
    };
    let symbols = visit::collect(&tree, source, language);
    let partial = readable.is_some() || tree.root_node().has_error();
    (
        SourceOutline {
            symbols,
            lines,
            partial,
        },
        Some(tree),
    )
}

/// What is between the giant lines, or `None` when there are no such lines.
fn readable_ranges(source: &str) -> Option<Vec<Range>> {
    if source.len() < GIANT_LINE_BYTES {
        return None;
    }
    let position = |byte, row| (byte, Point::new(row, 0));
    let mut ranges = Vec::new();
    let mut from = position(0, 0);
    let (mut start, mut found) = (0, false);
    let ends = memchr::memchr_iter(b'\n', source.as_bytes()).map(|at| at + 1);
    let ends = ends.chain((!source.ends_with('\n')).then_some(source.len()));
    let mut add = |(start_byte, start_point), (end_byte, end_point)| {
        if start_byte < end_byte {
            ranges.push(Range {
                start_byte,
                end_byte,
                start_point,
                end_point,
            });
        }
    };
    let mut rows = 0;
    for (row, end) in ends.enumerate() {
        if end - start >= GIANT_LINE_BYTES {
            found = true;
            add(from, position(start, row));
            from = position(end, row + 1);
        }
        start = end;
        rows = row + 1;
    }
    add(from, position(source.len(), rows));
    found.then_some(ranges)
}

fn parse_tree(parser: &mut Parser, source: &str) -> Option<Tree> {
    let started = Instant::now();
    let mut watch = |_: &ParseState| started.elapsed() > PARSE_TIMEOUT;
    let options = ParseOptions::new().progress_callback(&mut watch);
    let mut chunk = |at: usize, _| source.as_bytes().get(at..).unwrap_or_default();
    let tree = parser.parse_with_options(&mut chunk, None, Some(options));
    if tree.is_none() {
        // Otherwise the next file would continue this parse.
        parser.reset();
    }
    tree
}

/// The first named child of a kind.
fn child_of_kind<'t>(node: Node<'t>, kind: &str) -> Option<Node<'t>> {
    let mut cursor = node.walk();
    node.named_children(&mut cursor)
        .find(|child| child.kind() == kind)
}

/// Every name a declaration binds.
fn bound_names(node: Node<'_>) -> Vec<Node<'_>> {
    let mut cursor = node.walk();
    node.children_by_field_name("name", &mut cursor).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_reused_parser_answers_like_a_new_one() {
        let files = [
            (Language::Rust, "struct A;\nimpl A { fn go(&self) {} }\n"),
            (
                Language::Python,
                "class B:\n    def go(self):\n        \"\"\"open",
            ),
            (Language::Swift, "struct C { func go() { \"\"\"\n"),
            (Language::TypeScript, "class D { go(): void { `${"),
            (Language::Go, "package e\nfunc Go() {}\n"),
            (Language::Shell, "go() {\n}\n"),
            (Language::Rust, "fn again() {}\n"),
        ];
        let mut reused = Parser::new();
        for _ in 0..2 {
            for (language, source) in files {
                let again = parse(&mut reused, language, source).0;
                assert_eq!(again, outline_source(language, source), "{language}");
            }
        }
    }

    #[test]
    fn giant_lines_are_stepped_over() {
        let giant = format!("const data = [{}];", "0,".repeat(GIANT_LINE_BYTES));
        let names = |source: &str| -> (Vec<(String, usize)>, bool) {
            let outline = outline_source(Language::JavaScript, source);
            let symbols = outline.symbols.into_iter();
            let found = symbols.map(|s| (s.name, s.span.start)).collect();
            (found, outline.partial)
        };
        let at = |name: &str, line| (name.to_owned(), line);
        let around = format!("function a() {{}}\n{giant}\nfunction b() {{}}\n");
        assert_eq!(names(&around), (vec![at("a", 1), at("b", 3)], true));
        let last = format!("function a() {{}}\n{giant}");
        assert_eq!(names(&last), (vec![at("a", 1)], true));
        assert_eq!(names(&giant), (vec![], true));
        // The next file is read as a whole again.
        let mut parser = Parser::new();
        let _ = parse(&mut parser, Language::JavaScript, &around);
        let next = parse(&mut parser, Language::JavaScript, "function c() {}\n").0;
        assert_eq!((next.symbols.len(), next.partial), (1, false));
    }

    #[test]
    fn a_scan_past_its_deadline_says_so() {
        let source = "int a(void) {\n}\n".repeat(3);
        let (all, partial) = lines::scan(Language::C, &source, Instant::now() + PARSE_TIMEOUT);
        assert_eq!((all.len(), partial), (3, false));
        let (some, partial) = lines::scan(Language::C, &source, Instant::now());
        assert_eq!((some.len(), partial), (0, true));
    }

    #[test]
    fn an_impl_is_named_after_its_innermost_type() {
        for (target, name) in [
            ("Bar", "Bar"),
            ("&Bar<T>", "Bar"),
            ("&'a mut path::Bar<T>", "Bar"),
            ("&&Bar<&str>", "Bar"),
        ] {
            let source = format!("impl<'a, T> Foo for {target} {{}}\n");
            let symbols = outline_source(Language::Rust, &source).symbols;
            assert_eq!(symbols[0].name, name, "{target}");
        }
    }

    #[test]
    fn deep_nesting_does_not_overflow_the_stack() {
        let parentheses = ("fn a() { ", "(", "1", ")", " }");
        let functions = ("", "fn a() {\n", "", "}", "");
        let modules = ("", "mod a {\n", "fn a() {}", "}", "");
        for (start, open, middle, close, end) in [parentheses, functions, modules] {
            let depth = 20_000;
            let source = [
                start,
                &open.repeat(depth),
                middle,
                &close.repeat(depth),
                end,
            ]
            .concat();
            let small_stack = std::thread::Builder::new().stack_size(256 << 10);
            let outline = small_stack.spawn(move || outline_source(Language::Rust, &source));
            let outline = outline.unwrap().join().unwrap();
            assert!(outline.symbols.iter().any(|s| s.name == "a"), "{open}");
        }
    }
}
