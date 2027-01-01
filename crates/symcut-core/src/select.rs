//! Turns the paths of a request into files to read, one at a time.

use crate::{
    Error, Language, PathList, Result, Skipped, Workspace, parallel, trail::Known, walk::Walk,
    workspace::Target,
};
use std::{
    collections::{HashMap, HashSet, VecDeque},
    path::{Path, PathBuf},
};

/// Paths from a list that are checked in one go, on several threads.
const CHECKED_AT_ONCE: usize = 1024;
/// Refusals from one list that are reported one by one. The rest is counted.
const REPORTED_REFUSALS: usize = 20;

/// A file to read, and as what.
pub(crate) struct Job {
    pub(crate) target: Target,
    pub(crate) language: Language,
    /// Named by the caller, so a failure is worth reporting.
    pub(crate) named: bool,
    /// Which of the given paths it was found through.
    pub(crate) origin: usize,
}

/// The files that some paths stand for: each once, in the order the paths were given.
///
/// Directories are walked only as far as jobs are taken.
pub(crate) struct Jobs<'a> {
    workspace: &'a Workspace,
    /// Narrows walks and lists. A single one is also how to read a named file whose extension says
    /// nothing.
    languages: &'a [Language],
    source: Source<'a>,
    walk: Option<Walk<'a>>,
    ready: VecDeque<Job>,
    /// Files handed out so far, and for which given path. `None` when only one path is given, which
    /// cannot lead to a file twice.
    seen: Option<HashMap<PathBuf, usize>>,
    origin: usize,
    pub(crate) skipped: Skipped,
    /// Paths that stand for nothing. The others still count.
    pub(crate) errors: Vec<Error>,
    /// Given paths whose walk met rules it could not read. Nothing found through them may be shown,
    /// also not what was handed out before.
    pub(crate) void: HashSet<usize>,
}

/// Where the paths come from.
enum Source<'a> {
    /// Each was named on purpose: a mistake is an error, and a directory stands for its files.
    Named(Box<dyn Iterator<Item = &'a Path> + 'a>),
    /// Written by a program that knows nothing of source code. Deleted files and other formats
    /// are to be expected, refusals are not.
    Listed(Box<dyn Iterator<Item = &'a Path> + 'a>),
}

impl<'a> Jobs<'a> {
    pub(crate) fn named<P: AsRef<Path>>(
        workspace: &'a Workspace,
        paths: &'a [P],
        languages: &'a [Language],
    ) -> Self {
        let source = Source::Named(Box::new(paths.iter().map(AsRef::as_ref)));
        Self::new(workspace, source, languages, paths.len() > 1)
    }

    pub(crate) fn listed(
        workspace: &'a Workspace,
        list: &'a PathList,
        languages: &'a [Language],
    ) -> Self {
        let max = workspace.policy.max_files;
        let source = Source::Listed(Box::new(list.iter().take(max)));
        let mut jobs = Self::new(workspace, source, languages, true);
        jobs.skipped.file_limit_reached = list.iter().nth(max).is_some();
        jobs
    }

    fn new(
        workspace: &'a Workspace,
        source: Source<'a>,
        languages: &'a [Language],
        may_repeat: bool,
    ) -> Self {
        Self {
            workspace,
            languages,
            source,
            walk: None,
            ready: VecDeque::new(),
            seen: may_repeat.then(HashMap::new),
            origin: 0,
            skipped: Skipped::default(),
            errors: Vec::new(),
            void: HashSet::new(),
        }
    }

    /// Ends the search early. Paths that were named are still checked, so that a mistake or a
    /// refusal does not depend on how much room the paths before it took.
    pub(crate) fn stop(&mut self) {
        self.skipped
            .add(self.walk.take().map(|w| w.skipped).unwrap_or_default());
        self.ready.clear();
        if let Source::Named(rest) = &mut self.source {
            for path in rest {
                let problem = match self.workspace.resolve(path) {
                    Ok(target) if target.is_dir => None,
                    Ok(target) => language_of(&target, self.languages).err(),
                    Err(e) => Some(e),
                };
                self.errors.extend(problem);
            }
        }
    }

    /// Takes the next path, or the next few of a list. `None` when there are no more.
    fn advance(&mut self) -> Option<()> {
        match &mut self.source {
            Source::Named(paths) => {
                let path = paths.next()?;
                self.origin += 1;
                if let Err(e) = self.open(path) {
                    self.errors.push(e);
                }
            }
            Source::Listed(paths) => {
                let chunk: Vec<&Path> = paths.take(CHECKED_AT_ONCE).collect();
                if chunk.is_empty() {
                    return None;
                }
                // What a thread finds out about the disk is forgotten with the chunk, so that the
                // checks are never much older than the read.
                let known = || Known::new(self.workspace);
                let check =
                    |known: &mut Known<'_>, path: &&Path| self.workspace.resolve_with(known, path);
                for checked in parallel::map(&chunk, known, check) {
                    self.sort_in(checked);
                }
            }
        }
        Some(())
    }

    /// A path that was named.
    fn open(&mut self, path: &Path) -> Result<()> {
        let target = self.workspace.resolve(path)?;
        if target.is_dir {
            self.walk = Some(Walk::new(self.workspace, &target, self.languages)?);
        } else {
            let language = language_of(&target, self.languages)?;
            self.offer(target, language, true);
        }
        Ok(())
    }

    /// A path from a list.
    fn sort_in(&mut self, checked: Result<Target>) {
        match checked {
            Err(Error::NotFound { .. }) => self.skipped.missing += 1,
            Ok(target) if target.is_dir => self.skipped.unreadable += 1,
            Ok(target) => {
                let language = target.language();
                if let Some(language) = language.filter(|l| l.is_among(self.languages)) {
                    self.offer(target, language, false);
                }
            }
            Err(refusal) if self.errors.len() < REPORTED_REFUSALS => self.errors.push(refusal),
            Err(Error::SymlinkRefused { .. }) => self.skipped.symlinks += 1,
            Err(_) => self.skipped.denied += 1,
        }
    }

    fn offer(&mut self, target: Target, language: Language, named: bool) {
        if let Some(seen) = &mut self.seen {
            if seen.contains_key(&target.path) {
                return;
            }
            seen.insert(target.path.clone(), self.origin);
        }
        self.ready.push_back(Job {
            target,
            language,
            named,
            origin: self.origin,
        });
    }
}

impl Iterator for Jobs<'_> {
    type Item = Job;

    fn next(&mut self) -> Option<Job> {
        loop {
            if let Some(job) = self.ready.pop_front() {
                return Some(job);
            }
            let Some(walk) = &mut self.walk else {
                self.advance()?;
                continue;
            };
            match walk.next() {
                Some(Ok(target)) => {
                    if let Some(language) = target.language() {
                        self.offer(target, language, false);
                    }
                }
                Some(Err(e)) => {
                    self.errors.push(e);
                    self.void.insert(self.origin);
                    self.walk = None;
                    if let Some(seen) = &mut self.seen {
                        // Another path may still lead to these files.
                        seen.retain(|_, origin| *origin != self.origin);
                    }
                }
                None => {
                    self.skipped.add(walk.skipped);
                    self.walk = None;
                }
            }
        }
    }
}

/// How to read a file that was named. One whose extension says nothing takes a single language
/// from the request.
fn language_of(target: &Target, languages: &[Language]) -> Result<Language> {
    let assumed = match languages {
        [only] => Some(*only),
        _ => None,
    };
    let language = target.language().or(assumed);
    language.ok_or_else(|| Error::UnknownLanguage {
        path: target.shown.clone(),
    })
}
