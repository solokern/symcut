//! `refs`: where a name is used, and inside which definition.

use crate::{
    Error, Language, Result, Skipped, SourceOutline, Symbol, Workspace,
    extract::{self, GIANT_LINE_BYTES},
    parallel,
    select::{Job, Selection},
    text,
};
use memchr::memmem::Finder;
use std::{collections::HashSet, ops::Range, path::Path, ptr};
use tree_sitter::{Parser, Tree};

const LINE_CHARS: usize = 140;
/// Mentions on one line that are looked at to decide what the line is.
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

/// What a mention of a name is. Ordered by how much it matters.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[non_exhaustive]
pub enum RefKind {
    /// The name is defined here.
    Definition,
    /// The name is used in code.
    Reference,
    /// The name appears in a string literal.
    String,
    /// The name appears in a comment.
    Comment,
}

impl RefKind {
    /// The lowercase name used in output.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Definition => "definition",
            Self::Reference => "reference",
            Self::String => "string",
            Self::Comment => "comment",
        }
    }
}

/// A line that mentions the name.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Reference {
    /// 1-based.
    pub line: usize,
    /// The most important mention on the line.
    pub kind: RefKind,
    /// The enclosing definitions, as in `Store.open`. Empty at the top level.
    pub within: String,
    /// The line, cut to a window around the name when it is long.
    pub text: String,
}

/// The mentions in one file.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct FileRefs {
    /// Relative to the workspace when inside it.
    pub path: String,
    /// In line order.
    pub refs: Vec<Reference>,
}

/// Every mention of a name.
#[derive(Debug, Default)]
#[non_exhaustive]
pub struct RefsReport {
    /// Files that define the name, then files that use it, then files that only mention it.
    pub files: Vec<FileRefs>,
    /// Files that were searched.
    pub scanned: usize,
    /// What directory walks left out.
    pub skipped: Skipped,
    /// Paths that could not be searched. The others still were.
    pub errors: Vec<Error>,
}

impl RefsReport {
    /// The number of lines found.
    #[must_use]
    pub fn total(&self) -> usize {
        self.files.iter().map(|f| f.refs.len()).sum()
    }
}

impl Workspace {
    /// Finds whole-word mentions of `symbol` in the source files of the workspace. `languages`
    /// narrows the search; empty means every language.
    ///
    /// Names are matched as text and explained with the syntax tree. Two unrelated definitions
    /// with one name are not told apart. On lines of 64 KiB or more, as in minified bundles, a
    /// name is judged by the word before it.
    ///
    /// ```
    /// use symcut_core::{Policy, RefKind, Workspace};
    /// # let dir = tempfile::tempdir()?;
    /// # std::fs::write(dir.path().join("a.py"), "def tax(): ...\n\ndef total():\n    return tax()\n")?;
    ///
    /// let workspace = Workspace::open(Some(dir.path()), Policy::default())?;
    /// let report = workspace.refs("tax", &[])?;
    /// let refs = &report.files[0].refs;
    /// assert_eq!((refs[0].line, refs[0].kind), (1, RefKind::Definition));
    /// assert_eq!((refs[1].line, refs[1].within.as_str()), (4, "total"));
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    ///
    /// # Errors
    ///
    /// [`Error::InvalidSymbol`] when `symbol` is empty or holds white space,
    /// [`Error::PolicyDenied`] when a pattern covers the whole workspace, and
    /// [`Error::InvalidRules`] for a directory whose own rules cannot be read.
    pub fn refs(&self, symbol: &str, languages: &[Language]) -> Result<RefsReport> {
        let mut report = self.refs_in(symbol, &["."], languages)?;
        report.errors.pop().map_or(Ok(report), Err)
    }

    /// Like [`refs`](Workspace::refs), but only in these files and directories. They are taken as
    /// [`outline`](Workspace::outline) takes them: a single language also tells how to read a
    /// named file whose extension says nothing, and a bad path does not stop the others.
    ///
    /// # Errors
    ///
    /// [`Error::InvalidSymbol`] when `symbol` is empty or holds white space.
    pub fn refs_in<P: AsRef<Path>>(
        &self,
        symbol: &str,
        paths: &[P],
        languages: &[Language],
    ) -> Result<RefsReport> {
        if symbol.is_empty() || symbol.contains(char::is_whitespace) {
            return Err(Error::InvalidSymbol {
                symbol: symbol.to_owned(),
            });
        }
        let needle = Needle {
            finder: Finder::new(symbol),
            name: symbol,
        };
        let Selection {
            jobs,
            skipped,
            errors,
        } = self.select(paths, languages);
        let mut report = RefsReport {
            skipped,
            errors,
            ..RefsReport::default()
        };
        let results = parallel::map(&jobs, Parser::new, |parser, job| {
            self.search(parser, job, &needle)
        });
        for (job, result) in jobs.into_iter().zip(results) {
            match result {
                Ok(refs) => {
                    report.scanned += 1;
                    if !refs.is_empty() {
                        report.files.push(FileRefs {
                            path: job.target.shown,
                            refs,
                        });
                    }
                }
                Err(e) if job.named => report.errors.push(e),
                Err(_) => report.skipped.unreadable += 1,
            }
        }
        let best = |file: &FileRefs| file.refs.iter().map(|r| r.kind).min();
        report.files.sort_by_key(best);
        Ok(report)
    }

    fn search(
        &self,
        parser: &mut Parser,
        job: &Job,
        needle: &Needle<'_>,
    ) -> Result<Vec<Reference>> {
        let source = self.read(&job.target)?;
        let hits = needle.hits(&source, job.language.is_ecma());
        if hits.is_empty() {
            return Ok(Vec::new());
        }
        let lines = lines_with(&source, &hits);
        let numbers: Vec<usize> = lines.iter().map(|line| line.number).collect();
        let is_worth_parsing = lines.iter().any(|line| !line.is_giant());
        let (outline, tree) = if is_worth_parsing {
            extract::parse(parser, job.language, &source)
        } else {
            (SourceOutline::default(), None)
        };
        let mut defining = HashSet::new();
        definition_lines(&outline.symbols, needle.name, &mut defining);
        let mut around = vec![Vec::new(); lines.len()];
        enclosing(&outline.symbols, needle.name, &numbers, &mut around);

        let references = lines.iter().zip(around).map(|(line, within)| {
            let hits = hits.get(line.hits.clone()).unwrap_or_default();
            Reference {
                line: line.number,
                kind: if defining.contains(&line.number) {
                    RefKind::Definition
                } else {
                    line.classify(tree.as_ref(), hits, needle.name.len())
                },
                within: within.join("."),
                text: text::window(line.text, line.offset(hits), LINE_CHARS),
            }
        });
        Ok(references.collect())
    }
}

/// A line that mentions the name at least once.
struct Line<'a> {
    /// 1-based.
    number: usize,
    /// The byte where it starts in the source.
    start: usize,
    text: &'a str,
    /// Which of all mentions are on this line.
    hits: Range<usize>,
}

/// Groups mentions, which are in order, by line. Every byte is looked at once.
fn lines_with<'a>(source: &'a str, hits: &[usize]) -> Vec<Line<'a>> {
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
    fn is_giant(&self) -> bool {
        self.text.len() >= GIANT_LINE_BYTES
    }

    /// Where the first mention is on the line.
    fn offset(&self, hits: &[usize]) -> usize {
        hits.first().map_or(0, |at| at - self.start)
    }

    /// The most important mention on a line that is not known to define the name.
    fn classify(&self, tree: Option<&Tree>, hits: &[usize], len: usize) -> RefKind {
        let tree = tree.filter(|_| !self.is_giant());
        let mut best = RefKind::Comment;
        for at in hits.iter().take(HITS_PER_LINE) {
            let kind = match tree {
                Some(tree) => by_syntax(tree, *at, len),
                None => self.by_words(at - self.start),
            };
            best = best.min(kind);
            if best <= RefKind::Reference {
                break;
            }
        }
        best
    }

    /// Judges a mention by the text before it, where there is no tree.
    fn by_words(&self, at: usize) -> RefKind {
        let comments = ["//", "/*", "* ", "#"];
        let line = self.text.trim_start();
        if comments.iter().any(|mark| line.starts_with(mark)) {
            return RefKind::Comment;
        }
        let before = self.text.get(..at).unwrap_or_default().trim_end();
        let word = before.rsplit(|c: char| !c.is_alphanumeric()).next();
        let defines = word.is_some_and(|word| DEFINING_WORDS.contains(&word));
        if defines && self.is_giant() {
            RefKind::Definition
        } else {
            RefKind::Reference
        }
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
struct Needle<'a> {
    finder: Finder<'a>,
    name: &'a str,
}

impl Needle<'_> {
    /// `dollar` makes `$` part of a name, as in JavaScript.
    fn hits(&self, source: &str, dollar: bool) -> Vec<usize> {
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
fn definition_lines(symbols: &[Symbol], name: &str, lines: &mut HashSet<usize>) {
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
fn enclosing<'s>(symbols: &'s [Symbol], name: &str, lines: &[usize], names: &mut [Vec<&'s str>]) {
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
        Needle {
            finder: Finder::new(name),
            name,
        }
        .hits(source, dollar)
        .len()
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
    }
}
