//! Reads `config.toml` and `.symcut.toml`.

use super::{Limits, MIN_BUDGET, Preset};
use serde::Deserialize;
use std::{
    env, fs,
    num::NonZeroUsize,
    path::{Path, PathBuf},
};
use symcut_core::read_regular_file;

pub(super) const REPO_FILE: &str = ".symcut.toml";
const MAX_BYTES: u64 = 64 << 10;

/// The contents of a config file. Unknown keys are errors, so that a typo in a deny list
/// cannot go unnoticed.
#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub(super) struct ConfigFile {
    pub(super) preset: Option<Preset>,
    pub(super) limits: Limits<Option<NonZeroUsize>>,
    pub(super) paths: Paths,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub(super) struct Paths {
    pub(super) ignore: Vec<String>,
    pub(super) deny: Vec<String>,
}

pub(super) fn load(path: &Path) -> Result<ConfigFile, String> {
    let bytes = read_regular_file(path, MAX_BYTES).map_err(|e| e.to_string())?;
    let shown = path.display();
    let text = String::from_utf8(bytes).map_err(|_| format!("{shown} is not UTF-8"))?;
    let file: ConfigFile = toml::from_str(&text).map_err(|e| format!("{shown}: {e}"))?;
    if file
        .limits
        .budget
        .is_some_and(|tokens| tokens.get() < MIN_BUDGET)
    {
        return Err(format!(
            "{shown}: limits.budget must be at least {MIN_BUDGET}"
        ));
    }
    Ok(file)
}

/// The first user config that exists. Links are followed: dotfile managers rely on them, and
/// this file belongs to the user rather than to a repository.
pub(super) fn user_file() -> Option<PathBuf> {
    let set = |name| {
        env::var_os(name)
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
    };
    let directories = if let Some(xdg) = set("XDG_CONFIG_HOME") {
        vec![xdg]
    } else {
        let home = set("HOME")?;
        let mut directories = vec![home.join(".config")];
        if cfg!(target_os = "macos") {
            directories.insert(0, home.join("Library/Application Support"));
        }
        directories
    };
    let files = directories.iter().map(|dir| dir.join("symcut/config.toml"));
    files
        .into_iter()
        .find_map(|file| fs::canonicalize(file).ok())
}

/// Every `.symcut.toml` that covers `start`, outermost first: from the top of the repository
/// down to `start` itself. Outside a repository only `start` counts.
///
/// A narrower root therefore cannot escape the rules of the repository around it.
pub(super) fn repo_files(start: &Path) -> Vec<PathBuf> {
    let exists = |path: &Path| fs::symlink_metadata(path).is_ok();
    let top = start
        .ancestors()
        .find(|dir| exists(&dir.join(".git")))
        .unwrap_or(start);
    let covering = start.ancestors().take_while(|dir| dir.starts_with(top));
    let mut files: Vec<PathBuf> = covering
        .map(|dir| dir.join(REPO_FILE))
        .filter(|file| exists(file))
        .collect();
    files.reverse();
    files
}
