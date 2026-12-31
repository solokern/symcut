//! Turns the paths of a request into files to read.

use crate::{Error, Language, Result, Skipped, Workspace, walk, workspace::Target};
use std::{collections::HashSet, path::Path};

/// A file to read, and as what.
pub(crate) struct Job {
    pub(crate) target: Target,
    pub(crate) language: Language,
    /// Named by the caller, so a failure is worth reporting.
    pub(crate) named: bool,
}

/// The files that some paths stand for.
#[derive(Default)]
pub(crate) struct Selection {
    /// Each file once, in the order the paths were given.
    pub(crate) jobs: Vec<Job>,
    pub(crate) skipped: Skipped,
    /// Paths that stand for nothing. The others still count.
    pub(crate) errors: Vec<Error>,
}

impl Workspace {
    /// `languages` narrows directory walks. A single one is also how to read a named file whose
    /// extension says nothing.
    pub(crate) fn select<P: AsRef<Path>>(&self, paths: &[P], languages: &[Language]) -> Selection {
        let mut selection = Selection::default();
        for path in paths {
            match self.jobs(path.as_ref(), languages, &mut selection.skipped) {
                Ok(found) => selection.jobs.extend(found),
                Err(e) => selection.errors.push(e),
            }
        }
        let mut seen = HashSet::new();
        let is_new = |job: &Job| seen.insert(job.target.path.clone());
        selection.jobs.retain(is_new);
        selection
    }

    fn jobs(&self, path: &Path, languages: &[Language], skipped: &mut Skipped) -> Result<Vec<Job>> {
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
