//! Finds the mentions of a name in a text, and tells what each of them is.

use super::RefKind;
use crate::{Symbol, extract::GIANT_LINE_BYTES};
use memchr::memmem::Finder;
use std::{collections::HashSet, ops::Range, ptr};
use tree_sitter::Tree;

/// Mentions that are looked up in the syntax tree to decide what one line is.
const HITS_PER_LINE: usize = 256;
/// Words before a name that is being defined, for lines that are not parsed.
const DEFINING_WORDS: &[&str] = &[
    "class",
    "const",
    "def",
    "enum",
    "fn",
    "fun",
    "func",
    "function",
    "interface",
    "let",
    "struct",
    "trait",
    "type",
    "var",
];

/// A line that mentions the name at least once.
pub(super) struct Line<'a> {
    /// 1-based.
    pub(super) number: usize,
    /// The byte where it starts in the source.
    start: usize,
    pub(super) text: &'a str,
    /// Which of all mentions are on this line.
    pub(super) hits: Range<usize>,
}

/// Groups mentions, which are in order, by line. Every byte is looked at once.
pub(super) fn lines_with<'a>(source: &'a str, hits: &[usize]) -> Vec<Line<'a>> {
    let bytes = source.as_bytes();
    let mut lines: Vec<Line<'a>> = Vec::new();
    // The line break at or after the last mention, and how many come before it.
    let (mut end, mut number) = (0, 1);
    for (index, &at) in hits.iter().enumerate() {
        if let Some(line) = lines.last_mut().filter(|_| at < end) {
            line.hits.end = index + 1;
            continue;
        }
        let passed = bytes.get(end..at).unwrap_or_default();
        number += memchr::memchr_iter(b'\n', passed).count();
        let start = memchr::memrchr(b'\n', passed).map_or(end, |i| end + i + 1);
        let rest = bytes.get(at..).unwrap_or_default();
        end = memchr::memchr(b'\n', rest).map_or(source.len(), |i| at + i);
        let text = source.get(start..end).unwrap_or_default();
        lines.push(Line {
            number,
            start,
            text: text.strip_suffix('\r').unwrap_or(text),
            hits: index..index + 1,
        });
    }
    lines
}

impl Line<'_> {
    /// True for lines that are not parsed.
    pub(super) fn is_giant(&self) -> bool {
        self.text.len() >= GIANT_LINE_BYTES
    }

    /// Where the first mention is on the line.
    pub(super) fn offset(&self, hits: &[usize]) -> usize {
        hits.first().map_or(0, |at| at - self.start)
    }

    /// The most important mention on a line that is not known to define the name.
    pub(super) fn classify(&self, tree: Option<&Tree>, hits: &[usize], len: usize) -> RefKind {
        if let Some(tree) = tree.filter(|_| !self.is_giant()) {
            let mut best = RefKind::Comment;
            for at in hits.iter().take(HITS_PER_LINE) {
                best = best.min(by_syntax(tree, *at, len));
                // The definitions in a tree are known, so there is nothing better to find.
                if best == RefKind::Reference {
                    break;
                }
            }
            return best;
        }
        let comments = ["//", "/*", "* ", "#"];
        let line = self.text.trim_start();
        if comments.iter().any(|mark| line.starts_with(mark)) {
            RefKind::Comment
        } else if self.is_giant() && hits.iter().any(|at| self.is_defined(at - self.start)) {
            // A whole bundle may be on this line, with the definition after any number of uses.
            RefKind::Definition
        } else {
            RefKind::Reference
        }
    }

    /// Judges a mention by the word before it, where there is no tree.
    fn is_defined(&self, at: usize) -> bool {
        let before = self.text.get(..at).unwrap_or_default().trim_end();
        let word = before.rsplit(|c: char| !c.is_alphanumeric()).next();
        word.is_some_and(|word| DEFINING_WORDS.contains(&word))
    }
}

/// Judges a mention by the smallest node around it.
fn by_syntax(tree: &Tree, at: usize, len: usize) -> RefKind {
    let node = tree.root_node().descendant_for_byte_range(at, at + len);
    let kind = node.map_or("", |node| node.kind());
    if kind.contains("comment") {
        RefKind::Comment
    } else if kind.contains("string") || kind.contains("str_text") {
        RefKind::String
    } else {
        RefKind::Reference
    }
}

/// Matches whole identifiers.
pub(super) struct Needle<'a> {
    finder: Finder<'a>,
    pub(super) name: &'a str,
}

impl<'a> Needle<'a> {
    pub(super) fn new(name: &'a str) -> Self {
        Self {
            finder: Finder::new(name),
            name,
        }
    }

    /// False when the text made from `bytes` cannot hold the name, which is much cheaper to tell than
    /// to make the text.
    pub(super) fn may_be_in(&self, bytes: &[u8]) -> bool {
        // Bytes that are not UTF-8 turn into this character, so the name may be there only afterwards.
        self.name.contains(char::REPLACEMENT_CHARACTER) || self.finder.find(bytes).is_some()
    }

    /// `dollar` makes `$` part of a name, as in JavaScript.
    pub(super) fn hits(&self, source: &str, dollar: bool) -> Vec<usize> {
        let in_name = |c: char| unicode_ident::is_xid_continue(c) || (dollar && c == '$');
        // A symbol such as `==` or `Store::` has no boundary on the sides without a letter.
        let bounded_start = self.name.starts_with(in_name);
        let bounded_end = self.name.ends_with(in_name);
        let is_whole = |&at: &usize| {
            let before = source.get(..at).unwrap_or_default();
            let after = source.get(at + self.name.len()..).unwrap_or_default();
            let runs_on = (bounded_start && before.ends_with(in_name))
                || (bounded_end && after.starts_with(in_name));
            !runs_on
        };
        self.finder
            .find_iter(source.as_bytes())
            .filter(is_whole)
            .collect()
    }
}

/// Collects the lines where `name` is defined.
pub(super) fn definition_lines(symbols: &[Symbol], name: &str, lines: &mut HashSet<usize>) {
    for symbol in symbols {
        if symbol.answers_to(name) && !symbol.kind.extends_type() {
            lines.insert(symbol.name_line);
        }
        definition_lines(&symbol.children, name, lines);
    }
}

/// Names the definitions around each line, outermost first. A definition is not inside itself.
///
/// Lines are in order. Symbols of one level share no more than their first and last line, so
/// this takes one step per symbol and line, not one per pair.
pub(super) fn enclosing<'s>(
    symbols: &'s [Symbol],
    name: &str,
    lines: &[usize],
    names: &mut [Vec<&'s str>],
) {
    let mut closest: Vec<Option<&Symbol>> = vec![None; lines.len()];
    for symbol in symbols.iter().filter(|s| !s.name.is_empty()) {
        let height = |s: &Symbol| s.span.end - s.span.start;
        let from = lines.partition_point(|line| *line < symbol.span.start);
        let to = lines.partition_point(|line| *line <= symbol.span.end);
        for slot in closest.get_mut(from..to).unwrap_or_default() {
            if slot.is_none_or(|other| height(symbol) < height(other)) {
                *slot = Some(symbol);
            }
        }
    }
    let (mut lines, mut names) = (lines, names);
    for run in closest.chunk_by(|a, b| a.map(ptr::from_ref) == b.map(ptr::from_ref)) {
        let (inside, later_lines) = lines.split_at(run.len());
        let (inside_names, later_names) = names.split_at_mut(run.len());
        if let Some(Some(symbol)) = run.first() {
            for (line, names) in inside.iter().zip(inside_names.iter_mut()) {
                names.extend(symbol.receiver.as_deref());
                if symbol.name_line != *line || !symbol.answers_to(name) {
                    names.push(&symbol.name);
                }
            }
            enclosing(&symbol.children, name, inside, inside_names);
        }
        (lines, names) = (later_lines, later_names);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn count(source: &str, name: &str, dollar: bool) -> usize {
        let hits = Needle::new(name).hits(source, dollar);
        hits.len()
    }

    #[test]
    fn only_whole_names_match() {
        assert_eq!(
            count("load loader reload load_all load(load)", "load", false),
            3
        );
        assert_eq!(count("naïve naï naïf", "naï", false), 1);
        assert_eq!(count("$load load$ load", "load", true), 1);
        assert_eq!(count("$load load$ load", "load", false), 3);
        assert_eq!(count("“load” —load…", "load", false), 2);
    }

    #[test]
    fn a_symbol_without_letters_needs_no_boundary() {
        assert_eq!(count("a==b", "==", false), 1);
        assert_eq!(count("Store::open", "Store::", false), 1);
    }

    #[test]
    fn lines_are_numbered_once_and_keep_their_mentions() {
        let source = "x x\r\n\n  x\ny\nx";
        let hits = [0, 2, 8, 12];
        let lines = lines_with(source, &hits);
        let found: Vec<_> = lines
            .iter()
            .map(|l| (l.number, l.start, l.text, l.hits.clone()))
            .collect();
        assert_eq!(
            found,
            [(1, 0, "x x", 0..2), (3, 6, "  x", 2..3), (5, 12, "x", 3..4)]
        );
    }

    #[test]
    fn giant_lines_are_judged_by_the_word_before() {
        let judge = |start: &str| {
            let text = format!("{start}{}", " ".repeat(GIANT_LINE_BYTES));
            let line = Line {
                number: 1,
                start: 0,
                text: &text,
                hits: 0..1,
            };
            line.classify(None, &[start.len() - 1], 1)
        };
        assert_eq!(judge("a();function x"), RefKind::Definition);
        assert_eq!(judge("a();myfunction x"), RefKind::Reference);
        assert_eq!(judge("a();x"), RefKind::Reference);
        assert_eq!(judge("// function x"), RefKind::Comment);
    }

    #[test]
    fn a_giant_line_defines_a_name_after_any_number_of_uses() {
        for uses in [1, HITS_PER_LINE + 1] {
            let text = format!(
                "var a = 0; {}function x() {{ {} }}",
                "x(); ".repeat(uses),
                "a++; ".repeat(GIANT_LINE_BYTES / 5)
            );
            let hits = Needle::new("x").hits(&text, true);
            let lines = lines_with(&text, &hits);
            assert!(lines.len() == 1 && hits.len() == uses + 1);
            assert_eq!(lines[0].classify(None, &hits, 1), RefKind::Definition);
        }
    }
}
