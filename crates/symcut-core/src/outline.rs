//! `outline`: signatures and line ranges, without bodies.

use crate::{
    Error, Language, Skipped, SourceOutline, Workspace, extract, parallel, walk, workspace::Target,
};
use std::{collections::HashSet, path::Path};
use tree_sitter::Parser;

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
        let mut report = OutlineReport::default();
        let mut jobs = Vec::new();
        for path in paths {
            match self.jobs(path.as_ref(), languages, &mut report.skipped) {
                Ok(found) => jobs.extend(found),
                Err(e) => report.errors.push(e),
            }
        }
        let mut seen = HashSet::new();
        jobs.retain(|job| seen.insert(job.target.path.clone()));

        let results = parallel::map(&jobs, Parser::new, |parser, job| {
            let source = self.read(&job.target)?;
            Ok::<_, Error>(extract::parse(parser, job.language, &source).0)
        });
        for (job, result) in jobs.into_iter().zip(results) {
            match result {
                Ok(outline) => report.files.push(FileOutline {
                    path: job.target.shown,
                    language: job.language,
                    outline,
                }),
                Err(e) if job.named => report.errors.push(e),
                Err(_) => report.skipped.unreadable += 1,
            }
        }
        report
    }

    fn jobs(
        &self,
        path: &Path,
        languages: &[Language],
        skipped: &mut Skipped,
    ) -> Result<Vec<Job>, Error> {
        let target = self.resolve(path)?;
        if target.is_dir {
            let (files, left_out) = walk::source_files(self, &target, languages)?;
            skipped.add(left_out);
            let job = |target: Target| {
                Some(Job {
                    language: target.language()?,
                    target,
                    named: false,
                })
            };
            return Ok(files.into_iter().filter_map(job).collect());
        }
        let assumed = match languages {
            [only] => Some(*only),
            _ => None,
        };
        let language = target
            .language()
            .or(assumed)
            .ok_or_else(|| Error::UnknownLanguage {
                path: target.shown.clone(),
            })?;
        Ok(vec![Job {
            target,
            language,
            named: true,
        }])
    }
}

struct Job {
    target: Target,
    language: Language,
    /// Named by the caller, so a failure is worth reporting.
    named: bool,
}
