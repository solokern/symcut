//! `refs`: where a name is used, and inside which definition.

use crate::{
    Error, Language, Result, Skipped, Symbol, Workspace, extract, parallel, text, walk,
    workspace::Target,
};
use memchr::memmem::Finder;
use tree_sitter::{Parser, Tree};

const LINE_CHARS: usize = 140;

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
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct RefsReport {
    /// Files that define the name, then files that use it, then files that only mention it.
    pub files: Vec<FileRefs>,
    /// Files that were searched.
    pub scanned: usize,
    /// What the walk left out.
    pub skipped: Skipped,
}

impl RefsReport {
    /// The number of lines found.
    #[must_use]
    pub fn total(&self) -> usize {
        self.files.iter().map(|f| f.refs.len()).sum()
    }
}

impl Workspace {
    /// Finds whole-word mentions of `symbol` in source files. `languages` narrows the search;
    /// empty means every language.
    ///
    /// Names are matched as text and explained with the syntax tree. Two unrelated
    /// definitions with one name are not told apart.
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
    /// [`Error::InvalidSymbol`] when `symbol` is empty or holds white space.
    pub fn refs(&self, symbol: &str, languages: &[Language]) -> Result<RefsReport> {
        if symbol.is_empty() || symbol.contains(char::is_whitespace) {
            return Err(Error::InvalidSymbol {
                symbol: symbol.to_owned(),
            });
        }
        let needle = Needle {
            finder: Finder::new(symbol),
            name: symbol,
        };
        let (targets, skipped) = walk::source_files(self, &self.top(), languages);
        let mut report = RefsReport {
            skipped,
            ..RefsReport::default()
        };
        let results = parallel::map(&targets, Parser::new, |parser, t| {
            self.search(parser, t, &needle)
        });
        for (target, result) in targets.into_iter().zip(results) {
            let Ok(refs) = result else {
                report.skipped.unreadable += 1;
                continue;
            };
            report.scanned += 1;
            if !refs.is_empty() {
                report.files.push(FileRefs {
                    path: target.shown,
                    refs,
                });
            }
        }
        let best = |file: &FileRefs| file.refs.iter().map(|r| r.kind).min();
        report.files.sort_by_key(best);
        Ok(report)
    }

    fn search(
        &self,
        parser: &mut Parser,
        target: &Target,
        needle: &Needle<'_>,
    ) -> Result<Vec<Reference>> {
        let source = self.read(target)?;
        let Some(language) = target.language() else {
            return Ok(Vec::new());
        };
        let hits = needle.hits(&source, language.is_ecma());
        if hits.is_empty() {
            return Ok(Vec::new());
        }
        let (outline, tree) = extract::parse(parser, language, &source);
        let mut refs: Vec<Reference> = Vec::new();
        let (mut line, mut counted) = (1, 0);
        for at in hits {
            let passed = source.as_bytes().get(counted..at).unwrap_or_default();
            line += memchr::memchr_iter(b'\n', passed).count();
            counted = at;
            let start = source
                .get(..at)
                .and_then(|s| s.rfind('\n'))
                .map_or(0, |i| i + 1);
            let text = source
                .get(start..)
                .and_then(|s| s.lines().next())
                .unwrap_or_default();
            let kind = if defines(&outline.symbols, needle.name, line) {
                RefKind::Definition
            } else {
                classify(tree.as_ref(), at, needle.name.len(), text)
            };
            if let Some(last) = refs.last_mut().filter(|r| r.line == line) {
                last.kind = last.kind.min(kind);
                continue;
            }
            refs.push(Reference {
                line,
                kind,
                within: enclosing(&outline.symbols, needle.name, line),
                text: text::window(text, at - start, LINE_CHARS),
            });
        }
        Ok(refs)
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

/// Judges a mention by the smallest node around it.
fn classify(tree: Option<&Tree>, at: usize, len: usize, line: &str) -> RefKind {
    let Some(node) = tree.and_then(|t| t.root_node().descendant_for_byte_range(at, at + len))
    else {
        let comment = ["//", "/*", "* ", "#"]
            .iter()
            .any(|c| line.trim_start().starts_with(c));
        return if comment {
            RefKind::Comment
        } else {
            RefKind::Reference
        };
    };
    let kind = node.kind();
    if kind.contains("comment") {
        RefKind::Comment
    } else if kind.contains("string") || kind.contains("str_text") {
        RefKind::String
    } else {
        RefKind::Reference
    }
}

/// True when a definition of `name` is written on this line.
fn defines(symbols: &[Symbol], name: &str, line: usize) -> bool {
    let around = symbols.iter().filter(|s| s.span.contains(line));
    around
        .into_iter()
        .any(|s| s.is_named_on(line, name) || defines(&s.children, name, line))
}

/// The definitions around a line. A definition is not inside itself.
fn enclosing(symbols: &[Symbol], name: &str, line: usize) -> String {
    let mut names: Vec<&str> = Vec::new();
    let mut level = symbols;
    loop {
        let around = level
            .iter()
            .filter(|s| s.span.contains(line) && !s.name.is_empty());
        let Some(symbol) = around.min_by_key(|s| s.span.end - s.span.start) else {
            return names.join(".");
        };
        names.extend(symbol.receiver.as_deref());
        if symbol.name_line != line || !symbol.answers_to(name) {
            names.push(&symbol.name);
        }
        level = &symbol.children;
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
}
