//! Turns source text into symbols. Each language module only says what a node defines.

mod definition;
mod ecma;
mod go;
mod lines;
mod python;
mod rust;
mod swift;

use crate::{Language, Symbol, SymbolKind};
use definition::Definition;
use std::time::{Duration, Instant};
use tree_sitter::{Node, ParseOptions, ParseState, Parser, Tree};

/// Far beyond any real file. Hostile input can make a grammar take minutes.
const PARSE_TIMEOUT: Duration = Duration::from_secs(5);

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
    /// Some syntax was not understood, so symbols may be missing.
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
        let (symbols, partial) = lines::scan(language, source);
        return (
            SourceOutline {
                symbols,
                lines,
                partial,
            },
            None,
        );
    };
    let tree = parser
        .set_language(&grammar)
        .ok()
        .and_then(|()| parse_tree(parser, source));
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
    let symbols = collect(&tree, source, language);
    let partial = tree.root_node().has_error();
    (
        SourceOutline {
            symbols,
            lines,
            partial,
        },
        Some(tree),
    )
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

/// A node whose children are being visited.
struct Level<'t> {
    node: Node<'t>,
    /// The definition made by `node`, waiting for its children.
    symbol: Option<Symbol>,
    children: Vec<Symbol>,
    /// Attributes since the last sibling that was not one.
    attributes: Vec<Node<'t>>,
    /// The closest enclosing definition.
    parent: Option<SymbolKind>,
    /// How many definitions are around the children.
    nesting: usize,
    /// Inside a function body, where definitions are local.
    local: bool,
}

/// Where a node is, for the language modules.
struct Context<'a, 't> {
    source: &'a str,
    language: Language,
    levels: &'a [Level<'t>],
}

impl<'a, 't> Context<'a, 't> {
    fn text(&self, node: Node<'t>) -> &'a str {
        self.source.get(node.byte_range()).unwrap_or_default()
    }

    fn field(&self, node: Node<'t>, name: &str) -> Option<&'a str> {
        node.child_by_field_name(name).map(|child| self.text(child))
    }

    fn parent(&self) -> Option<SymbolKind> {
        self.levels.last().and_then(|level| level.parent)
    }

    fn is_local(&self) -> bool {
        self.levels.last().is_some_and(|level| level.local)
    }

    /// Attributes written before the current node, in order.
    fn attributes(&self) -> &'a [Node<'t>] {
        self.levels
            .last()
            .map_or(&[], |level| level.attributes.as_slice())
    }

    /// Enclosing nodes, closest first. `Node::parent` would search from the root every time.
    fn ancestors(&self) -> impl Iterator<Item = Node<'t>> + 'a {
        self.levels.iter().rev().map(|level| level.node)
    }

    fn define(&self, node: Node<'t>) -> Option<Definition<'t>> {
        match self.language {
            Language::Rust => rust::define(self, node),
            Language::Swift => swift::define(self, node),
            Language::Python => python::define(self, node),
            Language::Go => go::define(self, node),
            _ => ecma::define(self, node),
        }
    }
}

/// Visits the tree without recursion: hostile input can nest deeper than any stack.
fn collect(tree: &Tree, source: &str, language: Language) -> Vec<Symbol> {
    let mut cursor = tree.walk();
    let mut levels = vec![Level {
        node: tree.root_node(),
        symbol: None,
        children: Vec::new(),
        attributes: Vec::new(),
        parent: None,
        nesting: 0,
        local: false,
    }];
    if !cursor.goto_first_child() {
        return Vec::new();
    }
    loop {
        let node = cursor.node();
        let next = Context {
            source,
            language,
            levels: &levels,
        }
        .enter(node);
        if let Some(level) = levels.last_mut() {
            match node.kind() {
                "attribute_item" => level.attributes.push(node),
                kind if kind.ends_with("comment") => {}
                _ => level.attributes.clear(),
            }
        }
        if cursor.goto_first_child() {
            levels.push(next);
            continue;
        }
        attach(&mut levels, next);
        while !cursor.goto_next_sibling() {
            let Some(done) = levels.pop() else {
                return Vec::new();
            };
            if !cursor.goto_parent() || levels.is_empty() {
                return done.children;
            }
            attach(&mut levels, done);
        }
    }
}

impl<'t> Context<'_, 't> {
    fn enter(&self, node: Node<'t>) -> Level<'t> {
        let mut level = Level {
            node,
            symbol: None,
            children: Vec::new(),
            attributes: Vec::new(),
            parent: self.parent(),
            nesting: self.levels.last().map_or(0, |level| level.nesting),
            local: self.is_local() || is_closure(node.kind()),
        };
        if !node.is_named() || level.nesting >= MAX_NESTING {
            return level;
        }
        if let Some(definition) = self.define(node) {
            level.local |= definition.opens_function();
            let mut symbol = definition.into_symbol(self);
            symbol.detail |= self.is_local();
            level.parent = Some(symbol.kind);
            level.nesting += 1;
            level.symbol = Some(symbol);
        }
        level
    }
}

/// Hands a finished level to the one around it.
fn attach(levels: &mut [Level<'_>], done: Level<'_>) {
    let Some(around) = levels.last_mut() else {
        return;
    };
    match done.symbol {
        Some(mut symbol) => {
            symbol.children = done.children;
            around.children.push(symbol);
        }
        None if around.children.is_empty() => around.children = done.children,
        None => around.children.extend(done.children),
    }
}

/// A nameless function: what it holds is local.
fn is_closure(kind: &str) -> bool {
    matches!(
        kind,
        "arrow_function"
            | "function_expression"
            | "generator_function"
            | "closure_expression"
            | "lambda_literal"
            | "lambda"
            | "func_literal"
    )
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
    fn deep_nesting_does_not_overflow_the_stack() {
        let parentheses = ("fn a() { ", "(", "1", ")", " }");
        let functions = ("", "fn a() { ", "", "}", "");
        let modules = ("", "mod a { ", "fn a() {}", "}", "");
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
