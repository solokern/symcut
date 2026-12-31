//! Where paths are resolved, and the checks every path passes before it can be read.

use crate::{
    Error, Language, Policy, Result,
    policy::{
        Local, Place,
        denylist::{is_always_denied_in, is_denied_unless_source},
    },
    reader, text,
};
use std::{
    borrow::Cow,
    fs,
    path::{Component, Path, PathBuf, absolute},
    sync::Arc,
};

/// A directory to answer questions about, and the policy for reading below it.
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
    /// The caller chose the root, so nothing outside it may be read.
    confined: bool,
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
    /// With a root, paths that lead outside it are refused. Without one, relative paths start
    /// at the current directory and may leave it.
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
        Ok(Self {
            written,
            real,
            confined: root.is_some(),
            policy,
        })
    }

    /// Checks a path as written and again after its symlinks are resolved.
    ///
    /// Names are judged before the disk is consulted, so that a refusal does not tell whether
    /// the file exists.
    ///
    /// # Errors
    ///
    /// [`Error::SecretDenied`], [`Error::PolicyDenied`], [`Error::OutsideRoot`],
    /// [`Error::InvalidRules`] or [`Error::NotFound`].
    pub fn resolve(&self, input: impl AsRef<Path>) -> Result<Target> {
        let input = input.as_ref();
        let shown = text::squeeze(&input.to_string_lossy());
        let joined = self.written.join(input);
        let written = normalize(&joined);
        refuse_always_denied(&written, &shown)?;
        let is_outside = |path: &Path| self.confined && !path.starts_with(&self.real);
        let found = fs::canonicalize(&joined);
        if is_outside(&written) && !written.starts_with(&self.written) {
            // Before any other answer, so that all paths out there look the same. An alias of the
            // workspace, such as `/tmp` for `/private/tmp`, is not outside.
            let place = found
                .as_ref()
                .map_or_else(|_| would_be(&joined), Clone::clone);
            if is_outside(&place) {
                return Err(Error::OutsideRoot { path: shown });
            }
        }
        let is_dir = found.as_ref().is_ok_and(|p| p.is_dir());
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

        let exists = found.is_ok();
        let path = match found {
            Ok(path) => path,
            // Where a broken link leads is not known, and not worth telling.
            Err(_) if self.confined && joined.is_symlink() => {
                return Err(Error::OutsideRoot { path: shown });
            }
            Err(_) => would_be(&joined),
        };
        refuse_always_denied(&path, &shown)?;
        if is_outside(&path) {
            return Err(Error::OutsideRoot { path: shown });
        }
        if path != mapped {
            self.screen(&path, is_dir, &shown)?;
        }
        let relative = self.below(&path);
        self.refuse_locally_denied(&path, &relative, is_dir, &shown)?;
        if !exists {
            return Err(Error::NotFound { path: shown });
        }
        Ok(Target {
            shown: self.shown(&path),
            relative,
            path,
            is_dir,
        })
    }

    /// How a path without symlinks is displayed: relative to the workspace when inside it.
    pub(crate) fn shown(&self, path: &Path) -> String {
        match path.strip_prefix(&self.real) {
            Ok(inside) if inside.as_os_str().is_empty() => ".".into(),
            Ok(inside) => text::squeeze(&inside.to_string_lossy()),
            Err(_) => text::squeeze(&path.to_string_lossy()),
        }
    }

    /// The rules of the directories between the workspace and `path`, outermost first. The
    /// workspace directory and `path` itself are not among them.
    pub(crate) fn rules_above(&self, path: &Path, relative: &Path) -> Result<Vec<Arc<Local>>> {
        if self.policy.local_file().is_none() {
            return Ok(Vec::new());
        }
        let between = relative.components().count().saturating_sub(1);
        let mut rules = Vec::new();
        for dir in path.ancestors().skip(1).take(between) {
            rules.extend(self.policy.rules_of(dir, &self.shown(dir))?);
        }
        rules.reverse();
        Ok(rules)
    }

    fn refuse_locally_denied(
        &self,
        path: &Path,
        relative: &Path,
        is_dir: bool,
        shown: &str,
    ) -> Result<()> {
        let place = Place {
            absolute: path,
            relative,
            is_dir,
        };
        for rules in self.rules_above(path, relative)? {
            if let Some(pattern) = rules.denying_pattern(place) {
                return Err(Error::PolicyDenied {
                    path: shown.to_owned(),
                    pattern: pattern.to_owned(),
                });
            }
        }
        Ok(())
    }

    /// The workspace directory itself.
    pub(crate) fn top(&self) -> Target {
        Target {
            path: self.real.clone(),
            relative: PathBuf::new(),
            shown: ".".into(),
            is_dir: true,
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

/// True for files that tier 2 of the denylist lets through.
pub(crate) fn is_source(path: &Path) -> bool {
    Language::from_path(path).is_some_and(Language::may_name_secrets)
}

fn refuse_always_denied(path: &Path, shown: &str) -> Result<()> {
    let mut directory = Cow::Borrowed("");
    for name in names(path) {
        if is_always_denied_in(&directory, &name) {
            return Err(Error::SecretDenied {
                path: shown.to_owned(),
            });
        }
        directory = name;
    }
    Ok(())
}

fn refuse_unless_source(path: &Path, shown: &str) -> Result<()> {
    if !is_source(path) && names(path).any(|n| is_denied_unless_source(&n)) {
        return Err(Error::SecretDenied {
            path: shown.to_owned(),
        });
    }
    Ok(())
}

fn names(path: &Path) -> impl Iterator<Item = Cow<'_, str>> {
    path.components().filter_map(|c| match c {
        Component::Normal(name) => Some(name.to_string_lossy()),
        _ => None,
    })
}

/// Where a path that does not exist would be: its closest existing parent without symlinks, and
/// the rest by name.
fn would_be(path: &Path) -> PathBuf {
    let mut parents = path.ancestors().skip(1);
    let place = parents.find_map(|parent| {
        let real = fs::canonicalize(parent).ok()?;
        Some(real.join(path.strip_prefix(parent).ok()?))
    });
    normalize(place.as_deref().unwrap_or(path))
}

/// Resolves `.` and `..` without looking at the disk.
fn normalize(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                let _ = out.pop();
            }
            _ => out.push(component),
        }
    }
    out
}

fn after_common(base: &Path, path: &Path) -> PathBuf {
    let mut rest = path.components();
    for shared in base.components() {
        let mut next = rest.clone();
        if next.next() != Some(shared) {
            break;
        }
        rest = next;
    }
    rest.as_path().to_path_buf()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dots_are_resolved_by_name() {
        assert_eq!(normalize(Path::new("/a/./b/../c")), Path::new("/a/c"));
        assert_eq!(normalize(Path::new("/../../a")), Path::new("/a"));
    }

    #[test]
    fn only_names_beyond_the_shared_part_count() {
        let rest = |base: &str, path: &str| after_common(Path::new(base), Path::new(path));
        assert_eq!(
            rest("/srv/a/app", "/srv/a/app/src/x.rs"),
            Path::new("src/x.rs")
        );
        assert_eq!(rest("/srv/a/app", "/srv/a/lib/x.rs"), Path::new("lib/x.rs"));
        assert_eq!(rest("/srv/a/app", "/srv"), Path::new(""));
        assert!(!rest("/srv", "/etc/hosts").has_root());
    }
}
