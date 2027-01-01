//! What may be read: the built-in floor plus limits and patterns chosen by the caller.

pub mod denylist;
mod local;

pub use local::LocalRules;
pub(crate) use local::{InvalidRules, Local};

use crate::{Error, Result};
use ignore::gitignore::{Gitignore, GitignoreBuilder};
use std::{
    iter,
    path::{Path, PathBuf},
};

/// Directories that hold dependencies and build output. Skipped in walks, readable when named.
const NOISE_DIRS: &[&str] = &[
    "node_modules",
    "bower_components",
    "vendor",
    "target",
    "dist",
    "build",
    "out",
    "coverage",
    "venv",
    "__pycache__",
    "site-packages",
    "pods",
    "carthage",
    "deriveddata",
];

/// Limits and patterns applied on top of the [`denylist`].
///
/// Patterns use `.gitignore` syntax without `!`: a pattern can only take paths away. Nothing
/// here can re-allow what the denylist refuses.
///
/// ```
/// use symcut_core::Policy;
///
/// let policy = Policy::default()
///     .max_file_bytes(512 * 1024)
///     .ignore(None, ["*.pb.go", "generated/"])?
///     .deny(None, ["internal/keys/"])?;
/// assert!(policy.deny(None, ["!.env"]).is_err());
/// # Ok::<(), symcut_core::Error>(())
/// ```
#[derive(Clone, Debug)]
pub struct Policy {
    pub(crate) max_file_bytes: u64,
    pub(crate) max_files: usize,
    ignored: Vec<Patterns>,
    denied: Vec<Patterns>,
    local: Option<local::Source>,
}

impl Default for Policy {
    fn default() -> Self {
        Self {
            max_file_bytes: Self::DEFAULT_MAX_FILE_BYTES,
            max_files: Self::DEFAULT_MAX_FILES,
            ignored: Vec::new(),
            denied: Vec::new(),
            local: None,
        }
    }
}

impl Policy {
    /// The size limit unless [`Policy::max_file_bytes`] changes it: 2 MiB.
    pub const DEFAULT_MAX_FILE_BYTES: u64 = 2 << 20;
    /// The largest accepted value for [`Policy::max_file_bytes`]: 16 MiB.
    pub const MAX_FILE_BYTES_CEILING: u64 = 16 << 20;
    /// The walk limit unless [`Policy::max_files`] changes it.
    pub const DEFAULT_MAX_FILES: usize = 100_000;

    /// Refuses larger files. Values above [`Policy::MAX_FILE_BYTES_CEILING`] are lowered to it.
    #[must_use]
    pub fn max_file_bytes(mut self, bytes: u64) -> Self {
        self.max_file_bytes = bytes.min(Self::MAX_FILE_BYTES_CEILING);
        self
    }

    /// Stops the walk or the list after this many files.
    #[must_use]
    pub fn max_files(mut self, files: usize) -> Self {
        self.max_files = files;
        self
    }

    /// Adds patterns to skip in walks. A path that is named directly is still read.
    ///
    /// Patterns are relative to `base`, an absolute path without symlinks, or to the
    /// workspace when it is `None`.
    ///
    /// # Errors
    ///
    /// [`Error::InvalidPattern`] for a malformed or negated pattern.
    pub fn ignore<P: AsRef<str>>(
        mut self,
        base: Option<&Path>,
        patterns: impl IntoIterator<Item = P>,
    ) -> Result<Self> {
        self.ignored.extend(Patterns::new(base, patterns)?);
        Ok(self)
    }

    /// Adds patterns that are refused everywhere, in any letter case. `base` is as in
    /// [`Policy::ignore`].
    ///
    /// # Errors
    ///
    /// [`Error::InvalidPattern`] for a malformed or negated pattern.
    pub fn deny<P: AsRef<str>>(
        mut self,
        base: Option<&Path>,
        patterns: impl IntoIterator<Item = P>,
    ) -> Result<Self> {
        self.denied.extend(Patterns::new(base, patterns)?);
        Ok(self)
    }

    /// True when no deny pattern was configured, which saves preparing paths to match.
    pub(crate) fn denies_nothing(&self) -> bool {
        self.denied.is_empty()
    }

    /// The deny pattern that covers a path or one of its parents.
    pub(crate) fn denying_pattern(&self, path: Place<'_>) -> Option<&str> {
        self.denied
            .iter()
            .find_map(|patterns| patterns.covering(path))
    }

    pub(crate) fn skips(&self, path: Place<'_>, name: &str) -> bool {
        name.starts_with('.')
            || (path.is_dir && NOISE_DIRS.contains(&name.to_ascii_lowercase().as_str()))
            || self.ignored.iter().any(|patterns| patterns.matching(path))
    }
}

/// A path in the forms that patterns are matched against.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Place<'a> {
    pub(crate) absolute: &'a Path,
    /// Without what it shares with the workspace directory.
    pub(crate) relative: &'a Path,
    pub(crate) is_dir: bool,
}

#[derive(Clone, Debug)]
struct Patterns {
    base: Option<PathBuf>,
    matcher: Gitignore,
}

impl Patterns {
    /// `None` for no patterns. Even an empty matcher costs time for each path.
    fn new<P: AsRef<str>>(
        base: Option<&Path>,
        patterns: impl IntoIterator<Item = P>,
    ) -> Result<Option<Self>> {
        let mut patterns = patterns.into_iter().peekable();
        if patterns.peek().is_none() {
            return Ok(None);
        }
        let mut builder = GitignoreBuilder::new("");
        let _ = builder.case_insensitive(true);
        for pattern in patterns {
            let pattern = pattern.as_ref().trim();
            if let Some(reason) = objection(pattern) {
                return Err(invalid(pattern, reason));
            }
            builder
                .add_line(None, pattern)
                .map_err(|e| invalid(pattern, &e.to_string()))?;
        }
        let matcher = builder.build().map_err(|e| invalid("", &e.to_string()))?;
        Ok(Some(Self {
            base: base.map(Path::to_path_buf),
            matcher,
        }))
    }

    /// The path below the base. The matcher panics on absolute paths, so those are left out.
    fn below_base<'a>(&self, path: Place<'a>) -> Option<&'a Path> {
        let below = match &self.base {
            Some(base) => path.absolute.strip_prefix(base).ok()?,
            None => path.relative,
        };
        (!below.has_root()).then_some(below)
    }

    /// True when a pattern matches this very path, whatever its parents are.
    fn matching(&self, path: Place<'_>) -> bool {
        let below = self.below_base(path);
        below.is_some_and(|below| self.matcher.matched(below, path.is_dir).is_ignore())
    }

    /// The pattern that matches this path or one of its parents. Parents too long to exist are left out:
    /// there is nothing in them to protect, and a list can name a path with a million of them.
    fn covering(&self, path: Place<'_>) -> Option<&str> {
        let below = self.below_base(path)?;
        let max = usize::try_from(libc::PATH_MAX).unwrap_or(usize::MAX);
        let parents = below.ancestors().skip(1);
        let parents = parents.filter(|dir| dir.as_os_str().len() < max);
        let places = iter::once((below, path.is_dir)).chain(parents.map(|dir| (dir, true)));
        let mut found = places.map(|(place, is_dir)| self.matcher.matched(place, is_dir));
        found.find_map(|m| m.inner().map(|glob| glob.original()))
    }
}

/// Lines that `.gitignore` syntax would accept but that would not add a restriction.
fn objection(pattern: &str) -> Option<&'static str> {
    if pattern.is_empty() || pattern.starts_with('#') {
        Some("it matches nothing")
    } else if pattern.starts_with('!') {
        Some("patterns can only take paths away, not re-include them")
    } else {
        None
    }
}

fn invalid(pattern: &str, reason: &str) -> Error {
    Error::InvalidPattern {
        pattern: pattern.to_owned(),
        reason: reason.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn denied(base: Option<&str>, pattern: &str, path: &str) -> bool {
        let policy = Policy::default()
            .deny(base.map(Path::new), [pattern])
            .unwrap();
        let absolute = Path::new("/repo").join(path);
        let relative = Path::new(path);
        policy
            .denying_pattern(Place {
                absolute: &absolute,
                relative,
                is_dir: false,
            })
            .is_some()
    }

    #[test]
    fn patterns_follow_gitignore_rules() {
        assert!(denied(None, "internal/keys/", "internal/keys/a.rs"));
        assert!(denied(None, "*.tfstate", "infra/prod.TFSTATE"));
        assert!(!denied(None, "/a.rs", "src/a.rs"));
    }

    #[test]
    fn patterns_can_have_a_base_of_their_own() {
        assert!(denied(Some("/repo/src"), "/a.rs", "src/a.rs"));
        assert!(!denied(Some("/repo/src"), "/a.rs", "a.rs"));
        assert!(!denied(Some("/elsewhere"), "a.rs", "a.rs"));
    }

    #[test]
    fn no_patterns_cost_nothing() {
        let none: [&str; 0] = [];
        let policy = Policy::default().ignore(None, none).unwrap();
        let policy = policy.deny(None, none).unwrap();
        assert!(policy.ignored.is_empty() && policy.denies_nothing());
    }

    #[test]
    fn patterns_cannot_re_include() {
        for pattern in ["!a.rs", " !a.rs", "", "# note", "[z-a]"] {
            assert!(
                Policy::default().deny(None, [pattern]).is_err(),
                "{pattern:?}"
            );
            assert!(
                Policy::default().ignore(None, [pattern]).is_err(),
                "{pattern:?}"
            );
        }
    }

    #[test]
    fn the_size_limit_has_a_ceiling() {
        let policy = Policy::default().max_file_bytes(u64::MAX);
        assert_eq!(policy.max_file_bytes, Policy::MAX_FILE_BYTES_CEILING);
    }
}
