//! Layers the settings: built-in defaults, user file, repository files, command line.
//!
//! The user and the command line may set any limit. A repository may be written by a stranger,
//! so its files can only make limits smaller and add patterns. No layer can touch the secret
//! denylist, which lives in `symcut-core` and is not configurable.

mod file;
mod preset;

pub(crate) use preset::Preset;

use crate::output::SecurityFloor;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize, Serializer};
use std::{fmt, num::NonZeroUsize, path::Path};
use symcut_core::{Policy, denylist};

/// Below this many tokens there is no room for anything but a file name.
pub(crate) const MIN_BUDGET: usize = 100;
/// Stands for "no limit". Shown as `null`.
const UNLIMITED: usize = usize::MAX;

#[expect(clippy::cast_possible_truncation, reason = "2 MiB fits in any usize")]
const DEFAULTS: Limits<usize> = Limits {
    max_lines: 400,
    budget: UNLIMITED,
    depth: UNLIMITED,
    max_refs: 50,
    max_file_bytes: Policy::DEFAULT_MAX_FILE_BYTES as usize,
    max_files: Policy::DEFAULT_MAX_FILES,
};

/// One `T` per limit: a number, an optional override, or a number with its origin.
#[derive(Clone, Copy, Debug, Default, Deserialize, JsonSchema, Serialize)]
#[serde(default, deny_unknown_fields)]
#[schemars(description = "The limits in force, each with the layer that set it.")]
pub(crate) struct Limits<T: Default> {
    /// Lines printed by `outline`.
    pub(crate) max_lines: T,
    /// Approximate tokens printed by `outline`.
    pub(crate) budget: T,
    /// Levels of nesting printed by `outline`.
    pub(crate) depth: T,
    /// References printed by `refs`.
    pub(crate) max_refs: T,
    /// Larger files are refused.
    pub(crate) max_file_bytes: T,
    /// The walk or the list stopped at `max_files`.
    pub(crate) max_files: T,
}

impl<T: Default> Limits<T> {
    fn map<U: Default>(self, f: impl Fn(T) -> U) -> Limits<U> {
        self.zip(Limits::<()>::default(), |value, ()| f(value))
    }

    fn zip<U: Default, V: Default>(self, other: Limits<U>, f: impl Fn(T, U) -> V) -> Limits<V> {
        Limits {
            max_lines: f(self.max_lines, other.max_lines),
            budget: f(self.budget, other.budget),
            depth: f(self.depth, other.depth),
            max_refs: f(self.max_refs, other.max_refs),
            max_file_bytes: f(self.max_file_bytes, other.max_file_bytes),
            max_files: f(self.max_files, other.max_files),
        }
    }
}

/// The layer a setting comes from, weakest first.
#[derive(Clone, Copy, Debug, Default, JsonSchema, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Origin {
    #[default]
    Default,
    User,
    Repo,
    Cli,
}

impl fmt::Display for Origin {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Default => "default",
            Self::User => "user",
            Self::Repo => "repo",
            Self::Cli => "cli",
        })
    }
}

#[derive(Clone, Copy, Debug, Default, JsonSchema, Serialize)]
#[schemars(deny_unknown_fields)]
pub(crate) struct Setting {
    /// `null` means no limit.
    #[serde(serialize_with = "null_if_unlimited")]
    #[schemars(with = "Option<usize>")]
    pub(crate) value: usize,
    pub(crate) origin: Origin,
}

#[derive(Debug, JsonSchema, Serialize)]
#[schemars(deny_unknown_fields)]
pub(crate) struct Pattern {
    pub(crate) pattern: String,
    pub(crate) origin: Origin,
}

/// The settings in force, and the policy they add up to.
#[derive(Debug)]
pub(crate) struct Config {
    pub(crate) limits: Limits<Setting>,
    pub(crate) ignore: Vec<Pattern>,
    pub(crate) deny: Vec<Pattern>,
    /// The files that were read, weakest first.
    pub(crate) files: Vec<String>,
    policy: Policy,
}

/// The settings of one layer.
struct Layer<'a> {
    origin: Origin,
    /// Where relative patterns start. The workspace when it is `None`.
    base: Option<&'a Path>,
    limits: Limits<Option<usize>>,
    ignore: Vec<String>,
    deny: Vec<String>,
}

impl Config {
    /// Reads every layer that applies to `root`, a directory without symlinks in its path.
    pub(crate) fn load(
        root: &Path,
        preset: Option<Preset>,
        flags: Limits<Option<NonZeroUsize>>,
    ) -> Result<Self, String> {
        let mut config = Self {
            limits: DEFAULTS.map(|value| Setting {
                value,
                origin: Origin::Default,
            }),
            ignore: Vec::new(),
            deny: Vec::new(),
            files: Vec::new(),
            policy: Policy::default(),
        };
        if let Some(path) = file::user_file() {
            config.apply_file(Origin::User, &path)?;
        }
        for path in file::repo_files(root) {
            config.apply_file(Origin::Repo, &path)?;
        }
        if let Some(preset) = preset {
            config.apply(Layer::from_preset(Origin::Cli, None, preset))?;
        }
        config.apply(Layer {
            limits: flags.map(|flag| flag.map(NonZeroUsize::get)),
            ..Layer::empty(Origin::Cli, None)
        })?;
        Ok(config)
    }

    pub(crate) fn policy(&self) -> Policy {
        let max_file_bytes = u64::try_from(self.limits.max_file_bytes.value).unwrap_or(u64::MAX);
        let policy = self.policy.clone().max_file_bytes(max_file_bytes);
        policy
            .max_files(self.limits.max_files.value)
            .local_rules(file::REPO_FILE, file::local_rules)
    }

    fn apply_file(&mut self, origin: Origin, path: &Path) -> Result<(), String> {
        let file = file::load(path)?;
        let in_file = |e| format!("{}: {e}", path.display());
        let base = if origin == Origin::Repo {
            path.parent()
        } else {
            None
        };
        // One layer: what the file says itself replaces what its preset says, and only the result
        // has to be tighter than the layers before.
        let mut layer = match file.preset {
            Some(preset) => Layer::from_preset(origin, base, preset),
            None => Layer::empty(origin, base),
        };
        let own = file.limits.map(|limit| limit.map(NonZeroUsize::get));
        layer.limits = layer.limits.zip(own, |preset, own| own.or(preset));
        layer.ignore.extend(file.paths.ignore);
        layer.deny.extend(file.paths.deny);
        self.apply(layer).map_err(in_file)?;
        self.files.push(path.display().to_string());
        Ok(())
    }

    fn apply(&mut self, layer: Layer<'_>) -> Result<(), String> {
        let Layer {
            origin,
            base,
            limits,
            ignore,
            deny,
        } = layer;
        self.limits = self.limits.zip(limits, |now, new| match new {
            // A repository can lower a limit, not raise it.
            Some(value) if origin != Origin::Repo || value < now.value => Setting { value, origin },
            _ => now,
        });
        let ceiling = usize::try_from(Policy::MAX_FILE_BYTES_CEILING).unwrap_or(UNLIMITED);
        let max_file_bytes = &mut self.limits.max_file_bytes.value;
        *max_file_bytes = ceiling.min(*max_file_bytes);

        let policy = std::mem::take(&mut self.policy)
            .ignore(base, &ignore)
            .and_then(|p| p.deny(base, &deny));
        self.policy = policy.map_err(|e| e.to_string())?;
        self.ignore.extend(
            ignore
                .into_iter()
                .map(|pattern| Pattern { pattern, origin }),
        );
        self.deny
            .extend(deny.into_iter().map(|pattern| Pattern { pattern, origin }));
        Ok(())
    }
}

impl<'a> Layer<'a> {
    fn empty(origin: Origin, base: Option<&'a Path>) -> Self {
        Self {
            origin,
            base,
            limits: Limits::default(),
            ignore: Vec::new(),
            deny: Vec::new(),
        }
    }

    fn from_preset(origin: Origin, base: Option<&'a Path>, preset: Preset) -> Self {
        let contents = preset.contents();
        let owned = |patterns: &[&str]| patterns.iter().map(ToString::to_string).collect();
        Self {
            origin,
            base,
            limits: contents.limits,
            ignore: owned(contents.ignore),
            deny: owned(contents.deny),
        }
    }
}

/// The built-in denylist as globs.
pub(crate) fn security_floor() -> SecurityFloor {
    let globs = |rules: &[denylist::Rule]| rules.iter().map(ToString::to_string).collect();
    let worktrees = denylist::WORKTREE_PARENTS.iter();
    SecurityFloor {
        always_denied: globs(denylist::ALWAYS_DENIED),
        except_below: worktrees.map(|parent| format!("{parent}/*/")).collect(),
        denied_unless_source: globs(denylist::DENIED_UNLESS_SOURCE),
    }
}

#[expect(
    clippy::trivially_copy_pass_by_ref,
    reason = "serde passes a reference"
)]
fn null_if_unlimited<S: Serializer>(value: &usize, serializer: S) -> Result<S::Ok, S::Error> {
    if *value == UNLIMITED {
        serializer.serialize_none()
    } else {
        serializer.serialize_some(value)
    }
}
