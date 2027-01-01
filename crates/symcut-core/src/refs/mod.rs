//! `refs`: where a name is used, and inside which definition.

mod mentions;

use crate::{
    Error, Language, PathList, Result, Skipped, SourceOutline, Workspace, extract,
    parallel::{self, Look},
    reader,
    select::{Job, Jobs},
    text,
};
use mentions::{Needle, definition_lines, enclosing, lines_with};
use std::{
    collections::{BTreeMap, HashSet},
    path::Path,
};
use tree_sitter::Parser;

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
        self.search(symbol, Jobs::named(self, paths, languages))
    }

    /// Like [`refs_in`](Workspace::refs_in), for a list that another program wrote. What a list may hold
    /// is told at [`outline_listed`](Workspace::outline_listed).
    ///
    /// # Errors
    ///
    /// [`Error::InvalidSymbol`] when `symbol` is empty or holds white space.
    pub fn refs_listed(
        &self,
        symbol: &str,
        list: &PathList,
        languages: &[Language],
    ) -> Result<RefsReport> {
        self.search(symbol, Jobs::listed(self, list, languages))
    }

    fn search(&self, symbol: &str, mut jobs: Jobs<'_>) -> Result<RefsReport> {
        if symbol.is_empty() || symbol.contains(char::is_whitespace) {
            return Err(Error::InvalidSymbol {
                symbol: symbol.to_owned(),
            });
        }
        let needle = Needle::new(symbol);
        // By given path, because what was found through some of them may have to be withdrawn.
        let mut searched: BTreeMap<usize, usize> = BTreeMap::new();
        let counted = jobs.by_ref().inspect(|job| {
            *searched.entry(job.origin).or_default() += 1;
        });
        let results = parallel::pipeline(
            counted,
            |job| self.look(job, &needle),
            Parser::new,
            |parser, hit| {
                let origin = hit.job.origin;
                (origin, Outcome::Found(hit.explain(parser, needle.name)))
            },
        );
        searched.retain(|origin, _| !jobs.void.contains(origin));
        let mut report = RefsReport {
            scanned: searched.values().sum(),
            skipped: jobs.skipped,
            errors: jobs.errors,
            ..RefsReport::default()
        };
        for (origin, outcome) in results {
            match outcome {
                _ if jobs.void.contains(&origin) => {}
                Outcome::Found(file) => report.files.push(file),
                Outcome::Failed(error) => {
                    report.scanned -= 1;
                    match error {
                        Some(error) => report.errors.push(error),
                        None => report.skipped.unreadable += 1,
                    }
                }
            }
        }
        let best = |file: &FileRefs| file.refs.iter().map(|r| r.kind).min();
        report.files.sort_by_key(best);
        Ok(report)
    }

    /// Reads a file and looks for the name. Most files end here, before their bytes are even checked
    /// to be text.
    fn look(&self, job: Job, needle: &Needle<'_>) -> Look<Hit, (usize, Outcome)> {
        let Job { target, .. } = &job;
        let max_bytes = self.policy.max_file_bytes;
        let bytes = match reader::read_text_bytes(&target.path, &target.shown, max_bytes) {
            Ok(bytes) => bytes,
            Err(e) => return Look::Done((job.origin, Outcome::Failed(job.named.then_some(e)))),
        };
        if !needle.may_be_in(&bytes) {
            return Look::Nothing;
        }
        let source = reader::into_text(bytes);
        let mentions = needle.hits(&source, job.language.is_ecma());
        if mentions.is_empty() {
            return Look::Nothing;
        }
        Look::More(Hit {
            job,
            source,
            mentions,
        })
    }
}

/// What became of a file, unless it does not mention the name.
enum Outcome {
    Found(FileRefs),
    /// It could not be read. The reason is given for files that were named.
    Failed(Option<Error>),
}

/// A file that mentions the name.
struct Hit {
    job: Job,
    source: String,
    /// The bytes where the name begins.
    mentions: Vec<usize>,
}

impl Hit {
    fn explain(self, parser: &mut Parser, name: &str) -> FileRefs {
        let Self {
            job,
            source,
            mentions,
        } = self;
        let lines = lines_with(&source, &mentions);
        let numbers: Vec<usize> = lines.iter().map(|line| line.number).collect();
        let is_worth_parsing = lines.iter().any(|line| !line.is_giant());
        let (outline, tree) = if is_worth_parsing {
            extract::parse(parser, job.language, &source)
        } else {
            (SourceOutline::default(), None)
        };
        let mut defining = HashSet::new();
        definition_lines(&outline.symbols, name, &mut defining);
        let mut around = vec![Vec::new(); lines.len()];
        enclosing(&outline.symbols, name, &numbers, &mut around);

        let references = lines.iter().zip(around).map(|(line, within)| {
            let hits = mentions.get(line.hits.clone()).unwrap_or_default();
            Reference {
                line: line.number,
                kind: if defining.contains(&line.number) {
                    RefKind::Definition
                } else {
                    line.classify(tree.as_ref(), hits, name.len())
                },
                within: within.join("."),
                text: text::window(line.text, line.offset(hits), LINE_CHARS),
            }
        });
        FileRefs {
            refs: references.collect(),
            path: job.target.shown,
        }
    }
}
