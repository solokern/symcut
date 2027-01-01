//! Rules that a directory brings along for itself and everything below it.

use super::{Patterns, Place, Policy};
use crate::{Error, Result, reader, text};
use std::{io, path::Path, sync::Arc};

const MAX_BYTES: u64 = 64 << 10;

/// Patterns written in a file such as `.symcut.toml`, relative to the directory it is in.
#[derive(Clone, Debug, Default)]
#[expect(
    clippy::exhaustive_structs,
    reason = "callers make these, and `..Default::default()` keeps them compiling"
)]
pub struct LocalRules {
    /// As in [`Policy::ignore`].
    pub ignore: Vec<String>,
    /// As in [`Policy::deny`].
    pub deny: Vec<String>,
}

/// Turns the text of a rules file into rules, or says what is wrong with it.
pub(super) type Parse = fn(&str) -> Result<LocalRules, String>;

/// The name of the files to look for, and how to read them.
#[derive(Clone, Copy, Debug)]
pub(super) struct Source {
    file: &'static str,
    parse: Parse,
}

/// The rules of one directory, ready to be matched.
#[derive(Debug)]
pub(crate) struct Local {
    ignored: Option<Patterns>,
    denied: Option<Patterns>,
}

/// Why the rules of a directory cannot be used. See [`Error::InvalidRules`].
#[derive(Clone, Debug)]
pub(crate) struct InvalidRules {
    path: String,
    reason: String,
}

impl From<InvalidRules> for Error {
    fn from(InvalidRules { path, reason }: InvalidRules) -> Self {
        Self::InvalidRules { path, reason }
    }
}

impl Local {
    pub(crate) fn ignores(&self, path: Place<'_>) -> bool {
        self.ignored.as_ref().is_some_and(|p| p.matching(path))
    }

    pub(crate) fn denying_pattern(&self, path: Place<'_>) -> Option<&str> {
        self.denied.as_ref()?.covering(path)
    }
}

impl Policy {
    /// Looks for a file called `file` in the directories below the workspace, and adds the rules
    /// that `parse` finds in it for that directory. The file of the workspace directory itself is
    /// left to the caller, who may want to read more from it.
    ///
    /// The file is read like any other: links are refused, and so is more than 64 KiB. One that
    /// cannot be read or parsed is an error, so that a mistake in a deny list is noticed.
    ///
    /// ```
    /// use symcut_core::{LocalRules, Policy, Workspace};
    /// # let dir = tempfile::tempdir()?;
    /// # std::fs::create_dir(dir.path().join("sub"))?;
    /// # std::fs::write(dir.path().join("sub/.deny"), "private.rs\n")?;
    /// # std::fs::write(dir.path().join("sub/private.rs"), "fn a() {}\n")?;
    ///
    /// let policy = Policy::default().local_rules(".deny", |text| {
    ///     let deny = text.lines().map(str::to_owned).collect();
    ///     Ok(LocalRules { deny, ..LocalRules::default() })
    /// });
    /// let workspace = Workspace::open(Some(dir.path()), policy)?;
    /// let refused = workspace.resolve("sub/private.rs").unwrap_err();
    /// assert_eq!(refused.code(), "POLICY_DENIED");
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    #[must_use]
    pub fn local_rules(mut self, file: &'static str, parse: Parse) -> Self {
        self.local = Some(Source { file, parse });
        self
    }

    /// The name of the files that hold local rules.
    pub(crate) fn local_file(&self) -> Option<&'static str> {
        self.local.map(|source| source.file)
    }

    /// The rules that `dir` brings along. `shown` is what it is called in errors.
    pub(crate) fn rules_of(
        &self,
        dir: &Path,
        shown: &str,
    ) -> Result<Option<Arc<Local>>, InvalidRules> {
        let Some(source) = self.local else {
            return Ok(None);
        };
        let path = dir.join(source.file);
        let bytes = match reader::read_regular_file(&path, MAX_BYTES) {
            Ok(bytes) => bytes,
            Err(Error::NotFound { .. }) => return Ok(None),
            Err(Error::Unreadable { source, .. })
                if source.kind() == io::ErrorKind::NotADirectory =>
            {
                return Ok(None);
            }
            Err(e) => return Err(invalid(source, shown, &e.to_string())),
        };
        let text = String::from_utf8(bytes).map_err(|_| invalid(source, shown, "not UTF-8"))?;
        let rules = (source.parse)(&text).map_err(|e| invalid(source, shown, &e))?;
        let compile = |patterns: Vec<String>| {
            let compiled = Patterns::new(Some(dir), &patterns);
            compiled.map_err(|e| invalid(source, shown, &e.to_string()))
        };
        Ok(Some(Arc::new(Local {
            ignored: compile(rules.ignore)?,
            denied: compile(rules.deny)?,
        })))
    }
}

fn invalid(source: Source, dir: &str, reason: &str) -> InvalidRules {
    let path = Path::new(dir).join(source.file);
    InvalidRules {
        path: text::squeeze(&path.to_string_lossy()),
        reason: reason.to_owned(),
    }
}
