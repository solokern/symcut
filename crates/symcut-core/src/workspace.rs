//! Where paths are resolved, and the checks every path passes before it can be read.

use crate::{
    Error, Language, Policy, Result,
    policy::{
        Local, Place,
        denylist::{
            WORKTREE_PARENTS, is_always_denied_in, is_denied_unless_source, is_worktree_parent,
        },
    },
    reader, text,
};
use std::{
    borrow::Cow,
    fs, io,
    path::{Component, Path, PathBuf, absolute},
    sync::Arc,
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
    /// How many names of `written` lead into the workspace. Fewer than all of them when a later one is
    /// a link that leads back to it.
    entrance: usize,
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
        let entrance = parents.iter().position(leads_in).map_or(0, |at| at + 1);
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
        let input = input.as_ref();
        let shown = text::squeeze(&input.to_string_lossy());
        let joined = self.written.join(input);
        let written = normalize(&joined);
        refuse_always_denied(&written, &shown)?;
        let is_outside = |path: &Path| !path.starts_with(&self.real);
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
        if leaves_worktree(&joined) {
            return Err(Error::SecretDenied { path: shown });
        }
        let is_linked = self.is_linked(&joined);
        let is_dir = !is_linked && found.as_ref().is_ok_and(|p| p.is_dir());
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

        let exists = found.is_ok();
        let path = found.unwrap_or_else(|_| would_be(&joined));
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

    /// True for a path that is too long for the system to open, whatever it leads to.
    pub(crate) fn is_overlong(&self, path: &Path) -> bool {
        let length = self.written.as_os_str().len() + 1 + path.as_os_str().len();
        usize::try_from(libc::PATH_MAX).is_ok_and(|max| length >= max)
    }

    /// True when a symlink is met on the way from the workspace directory to `path`, or when one
    /// leads into the workspace past its top. Links above the workspace do not count: `/tmp/app` may
    /// be another name for the workspace `/private/tmp/app`.
    fn is_linked(&self, path: &Path) -> bool {
        let mut at = PathBuf::new();
        let mut is_inside = false;
        // Most paths start with the workspace as it was written, and where that leads is known.
        let is_usual = self.entrance > 0 && path.starts_with(&self.written);
        for (index, component) in path.components().enumerate() {
            at.push(component);
            if !is_inside {
                is_inside = if is_usual {
                    index + 1 == self.entrance
                } else {
                    fs::canonicalize(&at).is_ok_and(|p| p == self.real)
                };
                continue;
            }
            match fs::symlink_metadata(&at) {
                Ok(meta) if meta.is_symlink() => return true,
                Ok(_) => {}
                // Nothing here, so nothing below it either.
                Err(_) => return false,
            }
        }
        !is_inside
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
        let mut dirs: Vec<&Path> = path.ancestors().skip(1).take(between).collect();
        dirs.reverse();
        // What is below a missing directory is missing too. Halving finds the first one, so that a long
        // path to nowhere costs no more than a short one.
        let is_there = |dir: &&Path| {
            let found = fs::symlink_metadata(dir);
            !found.is_err_and(|e| e.kind() == io::ErrorKind::NotFound)
        };
        dirs.truncate(dirs.partition_point(is_there));
        let mut rules = Vec::new();
        for dir in dirs {
            rules.extend(self.policy.rules_of(dir, &self.shown(dir))?);
        }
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
    let names: Vec<_> = names(path).collect();
    let mut directory = "";
    for (index, name) in names.iter().enumerate() {
        let from_here = names.get(index..).unwrap_or_default();
        if is_always_denied_in(directory, name) && !leads_into_worktree(from_here, path) {
            return Err(Error::SecretDenied {
                path: shown.to_owned(),
            });
        }
        directory = name;
    }
    Ok(())
}

/// True when `names`, the last ones of `path`, begin with an agent's directory that is only passed
/// on the way into a worktree. A file right in `worktrees/` is not in one.
fn leads_into_worktree(names: &[Cow<'_, str>], path: &Path) -> bool {
    let [home, parent, _worktree, inside @ ..] = names else {
        return false;
    };
    is_worktree_parent(home, parent) && (!inside.is_empty() || path.is_dir())
}

/// True when a `..` in `path` steps out of an agent's worktree, back to where its logins are.
fn leaves_worktree(path: &Path) -> bool {
    let mut at = PathBuf::new();
    path.components().any(|component| {
        step(&mut at, component);
        component == Component::ParentDir && WORKTREE_PARENTS.iter().any(|p| at.ends_with(p))
    })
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
    let parents: Vec<&Path> = path.ancestors().skip(1).collect();
    // Closest first. What is below a missing directory is missing too, so halving finds it.
    let missing = parents.partition_point(|parent| fs::metadata(parent).is_err());
    let place = parents.get(missing).and_then(|parent| {
        let real = fs::canonicalize(parent).ok()?;
        Some(real.join(path.strip_prefix(parent).ok()?))
    });
    normalize(place.as_deref().unwrap_or(path))
}

/// Resolves `.` and `..` without looking at the disk.
fn normalize(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for component in path.components() {
        step(&mut out, component);
    }
    out
}

fn step(at: &mut PathBuf, component: Component<'_>) {
    match component {
        Component::CurDir => {}
        Component::ParentDir => {
            let _ = at.pop();
        }
        _ => at.push(component),
    }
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
    fn the_way_out_of_a_worktree_is_noticed() {
        for (path, leaves) in [
            ("/r/.claude/worktrees/a/src/../b.rs", false),
            ("/r/.claude/worktrees/a/../b/c.rs", true),
            ("/r/.codex/worktrees/a/b/../../../auth", true),
            ("/r/worktrees/a/../b/c.rs", false),
            ("/r/.claude/worktrees/a/b.rs", false),
        ] {
            assert_eq!(leaves_worktree(Path::new(path)), leaves, "{path}");
        }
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
