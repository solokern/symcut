//! Where paths are resolved, and the checks every path passes before it can be read.

use crate::{
    Error, Language, Policy, Result,
    names::{after_common, leaves_worktree, normalize, refuse_always_denied, refuse_unless_source},
    policy::Place,
    reader, text,
    trail::{Known, Trail},
};
use std::{
    fs,
    path::{Path, PathBuf, absolute},
};

/// A directory to answer questions about, and the policy for reading below it. Nothing outside it
/// is read, and no symlink below it is followed.
///
/// ```
/// use symcut_core::{Policy, Workspace};
/// # let dir = tempfile::tempdir()?;
/// # std::fs::write(dir.path().join("lib.rs"), "pub fn hello() {}\n")?;
///
/// let workspace = Workspace::open(Some(dir.path()), Policy::default())?;
/// let slice = workspace.slice("lib.rs", "hello", None, 0)?;
/// assert_eq!(slice.matches[0].code, "pub fn hello() {}");
///
/// let refused = workspace.slice("../elsewhere.rs", "hello", None, 0).unwrap_err();
/// assert_eq!(refused.code(), "OUTSIDE_ROOT");
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
#[derive(Clone, Debug)]
pub struct Workspace {
    /// Absolute, as written by the caller.
    written: PathBuf,
    /// Absolute, with every symlink resolved.
    real: PathBuf,
    /// Which name of `written` leads into the workspace. Not the last one when that is a link that
    /// leads back to it.
    entrance: Option<usize>,
    pub(crate) policy: Policy,
}

/// A path that passed every check. There is no other way to make one, so holding a `Target`
/// proves that the policy was applied.
#[derive(Clone, Debug)]
pub struct Target {
    pub(crate) path: PathBuf,
    pub(crate) relative: PathBuf,
    pub(crate) shown: String,
    pub(crate) is_dir: bool,
}

impl Target {
    /// The path for display: relative to the workspace when inside it.
    #[must_use]
    pub fn display(&self) -> &str {
        &self.shown
    }

    /// True for a directory.
    #[must_use]
    pub fn is_dir(&self) -> bool {
        self.is_dir
    }

    /// The language, judged by the file name.
    #[must_use]
    pub fn language(&self) -> Option<Language> {
        Language::from_path(&self.path)
    }
}

impl Workspace {
    /// Opens `root`, or the current directory when it is `None`.
    ///
    /// Either way, relative paths start there and paths that lead outside are refused. The
    /// directory itself may be named by a symlink.
    ///
    /// # Errors
    ///
    /// [`Error::NotFound`], [`Error::NotADirectory`], or [`Error::SecretDenied`] when the
    /// directory itself is a known place for secrets.
    pub fn open(root: Option<&Path>, policy: Policy) -> Result<Self> {
        let given = root.unwrap_or(Path::new("."));
        let shown = text::squeeze(&given.to_string_lossy());
        let missing = |_| Error::NotFound {
            path: shown.clone(),
        };
        let written = normalize(&absolute(given).map_err(missing)?);
        refuse_always_denied(&written, &shown)?;
        let real = fs::canonicalize(given).map_err(missing)?;
        refuse_always_denied(&real, &shown)?;
        if !real.is_dir() {
            return Err(Error::NotADirectory { path: shown });
        }
        let mut parents: Vec<&Path> = written.ancestors().collect();
        parents.reverse();
        let leads_in = |path: &&Path| fs::canonicalize(path).is_ok_and(|p| p == real);
        let entrance = parents.iter().position(leads_in);
        Ok(Self {
            written,
            real,
            entrance,
            policy,
        })
    }

    /// Checks a path as written, refuses it when a symlink is on the way, and checks the place
    /// that the system finds for it.
    ///
    /// Names are judged before the disk is consulted, so that a refusal does not tell whether
    /// the file exists.
    ///
    /// # Errors
    ///
    /// [`Error::SecretDenied`], [`Error::PolicyDenied`], [`Error::OutsideRoot`],
    /// [`Error::SymlinkRefused`], [`Error::InvalidRules`] or [`Error::NotFound`].
    pub fn resolve(&self, input: impl AsRef<Path>) -> Result<Target> {
        self.resolve_with(&mut Known::new(self), input.as_ref())
    }

    /// Like [`resolve`](Workspace::resolve), for one of many paths that are checked in a row.
    ///
    /// No check is left out for a path that is too long to exist, or one that leads nowhere.
    pub(crate) fn resolve_with(&self, known: &mut Known<'_>, input: &Path) -> Result<Target> {
        let shown = text::path(input);
        let joined = self.written.join(input);
        let written = normalize(&joined);
        refuse_always_denied(&written, &shown)?;
        let is_outside = |path: &Path| !path.starts_with(&self.real);
        let Trail {
            place,
            exists,
            is_dir,
            is_linked,
        } = known.follow(&joined);
        // Before any other answer, so that all paths out there look the same. An alias of the
        // workspace, such as `/tmp` for `/private/tmp`, is not outside.
        if is_outside(&written) && !written.starts_with(&self.written) && is_outside(&place) {
            return Err(Error::OutsideRoot { path: shown });
        }
        if leaves_worktree(&joined) {
            return Err(Error::SecretDenied { path: shown });
        }
        let is_dir = is_dir && !is_linked;
        if input.is_relative() && !is_dir {
            // Every name the caller typed counts, also one that `..` shares with the workspace.
            refuse_unless_source(input, &shown)?;
        }
        // Symlinks above the workspace must not hide it from patterns with a base.
        let mapped = match written.strip_prefix(&self.written) {
            Ok(below) => self.real.join(below),
            Err(_) => written,
        };
        self.screen(&mapped, is_dir, &shown)?;
        if is_linked {
            return Err(Error::SymlinkRefused { path: shown });
        }

        refuse_always_denied(&place, &shown)?;
        if is_outside(&place) {
            return Err(Error::OutsideRoot { path: shown });
        }
        if place != mapped {
            self.screen(&place, is_dir, &shown)?;
        }
        let relative = self.below(&place);
        let at = Place {
            absolute: &place,
            relative: &relative,
            is_dir,
        };
        let rules = known.rules_above(&place)?;
        if let Some(pattern) = rules.iter().find_map(|rules| rules.denying_pattern(at)) {
            return Err(Error::PolicyDenied {
                path: shown,
                pattern: pattern.to_owned(),
            });
        }
        if !exists {
            return Err(Error::NotFound { path: shown });
        }
        Ok(Target {
            shown: self.shown(&place),
            relative,
            path: place,
            is_dir,
        })
    }

    /// Which name of `path` leads into the workspace, counted from zero. `None` when that takes a
    /// look at the disk. Most paths start with the workspace as it was written, and where that leads
    /// is known.
    pub(crate) fn entrance(&self, path: &Path) -> Option<usize> {
        let is_usual = path.starts_with(&self.written);
        self.entrance.filter(|_| is_usual)
    }

    /// How a path without symlinks is displayed: relative to the workspace when inside it.
    pub(crate) fn shown(&self, path: &Path) -> String {
        match path.strip_prefix(&self.real) {
            Ok(inside) if inside.as_os_str().is_empty() => ".".into(),
            Ok(inside) => text::squeeze(&inside.to_string_lossy()),
            Err(_) => text::squeeze(&path.to_string_lossy()),
        }
    }

    /// The workspace directory, absolute and without symlinks.
    #[must_use]
    pub fn root(&self) -> &Path {
        &self.real
    }

    /// Replaces the policy, for callers that must know the root before they can decide on one.
    #[must_use]
    pub fn with_policy(mut self, policy: Policy) -> Self {
        self.policy = policy;
        self
    }

    pub(crate) fn read(&self, target: &Target) -> Result<String> {
        reader::read_text(&target.path, &target.shown, self.policy.max_file_bytes)
    }

    /// Checks the names that are not shared with the workspace directory.
    fn screen(&self, path: &Path, is_dir: bool, shown: &str) -> Result<()> {
        let relative = self.below(path);
        if !is_dir {
            refuse_unless_source(&relative, shown)?;
        }
        let place = Place {
            absolute: path,
            relative: &relative,
            is_dir,
        };
        match self.policy.denying_pattern(place) {
            Some(pattern) => Err(Error::PolicyDenied {
                path: shown.to_owned(),
                pattern: pattern.to_owned(),
            }),
            None => Ok(()),
        }
    }

    /// The part of an absolute path after what it has in common with the workspace directory.
    /// A project may live under `secret-app/` or `target/`, so those names do not count, but
    /// every other name does, also for paths that leave the workspace.
    fn below(&self, path: &Path) -> PathBuf {
        let candidates = [&self.written, &self.real].map(|base| after_common(base, path));
        let shortest = candidates
            .into_iter()
            .min_by_key(|p| p.components().count());
        shortest.unwrap_or_default()
    }
}
