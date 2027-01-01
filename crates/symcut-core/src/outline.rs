//! `outline`: signatures and line ranges, without bodies.

use crate::{
    Error, Language, PathList, Skipped, SourceOutline, Workspace, extract, parallel,
    select::{Job, Jobs},
};
use std::path::Path;
use tree_sitter::Parser;

/// Files that are parsed before the caller is asked whether that is enough. Each wave is twice as
/// large as the one before, so that little is parsed in vain and long outlines rarely wait. Fixed
/// numbers, because what is looked at must not depend on the machine.
const FIRST_WAVE: usize = 64;
const LARGEST_WAVE: usize = 1024;

/// The outline of one file.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct FileOutline {
    /// Relative to the workspace when inside it.
    pub path: String,
    /// The language it was read as.
    pub language: Language,
    /// What it defines.
    pub outline: SourceOutline,
}

/// Outlines of files and directories.
#[derive(Debug, Default)]
#[non_exhaustive]
pub struct OutlineReport {
    /// In the order the paths were given, each directory in path order.
    pub files: Vec<FileOutline>,
    /// What directory walks left out.
    pub skipped: Skipped,
    /// Paths that could not be outlined. The others still were.
    pub errors: Vec<Error>,
    /// The caller had enough before the last file, so there is at least one more.
    pub stopped_early: bool,
}

impl Workspace {
    /// Outlines files, and every source file below directories.
    ///
    /// `languages` narrows directory walks; empty means every language. A single language also
    /// tells how to read a named file whose extension says nothing.
    ///
    /// ```
    /// use symcut_core::{Policy, Workspace};
    /// # let dir = tempfile::tempdir()?;
    /// # std::fs::write(dir.path().join("a.go"), "package a\n\nfunc Run(n int) error { return nil }\n")?;
    /// # std::fs::write(dir.path().join(".env"), "KEY=1")?;
    ///
    /// let workspace = Workspace::open(Some(dir.path()), Policy::default())?;
    /// let report = workspace.outline(&["."], &[]);
    /// assert_eq!(report.files[0].outline.symbols[0].signature, "func Run(n int) error");
    /// assert_eq!(report.skipped.denied, 1);
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    #[must_use]
    pub fn outline<P: AsRef<Path>>(&self, paths: &[P], languages: &[Language]) -> OutlineReport {
        self.outline_until(paths, languages, |_| false)
    }

    /// Like [`outline`](Workspace::outline), but stops when the caller has `enough`. So the time for a
    /// short answer does not grow with the size of the repository.
    ///
    /// `enough` is asked now and then, with all files so far. They are the first ones of the whole
    /// outline, in the same order, and how many they are does not depend on the machine.
    /// Directories after them are not even listed. Every path in `paths` is checked all the same.
    ///
    /// ```
    /// use symcut_core::{Policy, Workspace};
    /// # let dir = tempfile::tempdir()?;
    /// # for i in 0..500 { std::fs::write(dir.path().join(format!("{i:03}.rs")), "fn a() {}")?; }
    ///
    /// let workspace = Workspace::open(Some(dir.path()), Policy::default())?;
    /// let report = workspace.outline_until(&["."], &[], |files| files.len() >= 10);
    /// assert!(report.stopped_early && report.files.len() < 100);
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    #[must_use]
    pub fn outline_until<P: AsRef<Path>>(
        &self,
        paths: &[P],
        languages: &[Language],
        enough: impl FnMut(&[FileOutline]) -> bool,
    ) -> OutlineReport {
        self.outline_jobs(Jobs::named(self, paths, languages), enough)
    }

    /// Like [`outline_until`](Workspace::outline_until), for a list that another program wrote.
    ///
    /// Such a list names more than source code. Files in other formats, or in other languages than
    /// `languages`, are passed over. Deleted ones and directories are counted in
    /// [`OutlineReport::skipped`]. A path that is refused is an error, as it is when it is named
    /// directly. After the first 20 they are only counted.
    ///
    /// ```
    /// use symcut_core::{PathList, Policy, Separator, Workspace};
    /// # let dir = tempfile::tempdir()?;
    /// # std::fs::write(dir.path().join("a.rs"), "fn a() {}")?;
    ///
    /// let workspace = Workspace::open(Some(dir.path()), Policy::default())?;
    /// let changed = PathList::read(&b"a.rs\ngone.rs\nREADME.md\n.env\n"[..], Separator::Newline)?;
    /// let report = workspace.outline_listed(&changed, &[], |_| false);
    /// assert_eq!((report.files.len(), report.skipped.missing), (1, 2));
    /// assert_eq!(report.errors[0].code(), "SECRET_DENIED");
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    #[must_use]
    pub fn outline_listed(
        &self,
        list: &PathList,
        languages: &[Language],
        enough: impl FnMut(&[FileOutline]) -> bool,
    ) -> OutlineReport {
        self.outline_jobs(Jobs::listed(self, list, languages), enough)
    }

    fn outline_jobs(
        &self,
        mut jobs: Jobs<'_>,
        mut enough: impl FnMut(&[FileOutline]) -> bool,
    ) -> OutlineReport {
        let mut report = OutlineReport::default();
        // For each file, the given path it was found through.
        let mut origins: Vec<usize> = Vec::new();
        let mut wave = FIRST_WAVE;
        let mut is_enough = false;
        loop {
            // One more file is enough to know that there are more.
            let size = if is_enough { 1 } else { wave };
            let void = jobs.void.len();
            let mut batch: Vec<Job> = jobs.by_ref().take(size).collect();
            let is_last = batch.is_empty();
            if jobs.void.len() > void {
                // A walk met rules that it could not read, so nothing it found may be shown.
                batch.retain(|job| !jobs.void.contains(&job.origin));
                let mut from = origins.iter();
                let mut is_void = || from.next().is_some_and(|o| jobs.void.contains(o));
                report.files.retain(|_| !is_void());
                origins.retain(|origin| !jobs.void.contains(origin));
                is_enough = false;
            }
            if is_last {
                break;
            }
            if is_enough {
                report.stopped_early = true;
                jobs.stop();
                break;
            }
            let results = parallel::map(&batch, Parser::new, |parser, job| {
                let source = self.read(&job.target)?;
                Ok::<_, Error>(extract::parse(parser, job.language, &source).0)
            });
            for (job, result) in batch.into_iter().zip(results) {
                match result {
                    Ok(outline) => {
                        origins.push(job.origin);
                        report.files.push(FileOutline {
                            path: job.target.shown,
                            language: job.language,
                            outline,
                        });
                    }
                    Err(e) if job.named => report.errors.push(e),
                    Err(_) => report.skipped.unreadable += 1,
                }
            }
            wave = (wave * 2).min(LARGEST_WAVE);
            is_enough = enough(&report.files);
        }
        report.skipped.add(jobs.skipped);
        // Paths that could not be used come before files that could not be read.
        report.errors.splice(..0, jobs.errors);
        report
    }
}
