//! Lists source files below a directory.

use crate::{
    Language, Result, Workspace,
    policy::{
        Local, Place,
        denylist::{is_always_denied_in, is_denied_unless_source},
    },
    reader, text,
    workspace::{Target, is_source},
};
use ignore::gitignore::{Gitignore, GitignoreBuilder};
use std::{
    ffi::OsString,
    fs::{self, DirEntry},
    path::{Path, PathBuf},
    sync::Arc,
};

const GITIGNORE_BYTES: u64 = 1 << 20;

/// What a walk left out, so that a clean result is not overstated.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct Skipped {
    /// Refused by the denylist or a deny pattern.
    pub denied: usize,
    /// Links are never followed.
    pub symlinks: usize,
    /// Binary, over the size limit, or refused by the operating system.
    pub unreadable: usize,
    /// The walk stopped at [`Policy::max_files`](crate::Policy::max_files).
    pub file_limit_reached: bool,
}

impl Skipped {
    pub(crate) fn add(&mut self, other: Self) {
        self.denied += other.denied;
        self.symlinks += other.symlinks;
        self.unreadable += other.unreadable;
        self.file_limit_reached |= other.file_limit_reached;
    }
}

struct Pending {
    path: PathBuf,
    relative: PathBuf,
    prefix: String,
    /// A name on the way here speaks of secrets, so only source code may be read.
    suspicious: bool,
    ignores: Vec<Arc<Gitignore>>,
    /// Rules that this directory and those around it bring along.
    rules: Vec<Arc<Local>>,
}

impl Pending {
    /// How a directory entry is displayed.
    fn shown(&self, name: &str) -> String {
        text::squeeze(&format!("{}{name}", self.prefix))
    }
}

/// Lists files in path order. `languages` narrows the result, empty means every language.
///
/// Fails when a directory brings rules that cannot be read.
pub(crate) fn source_files(
    workspace: &Workspace,
    top: &Target,
    languages: &[Language],
) -> Result<(Vec<Target>, Skipped)> {
    let policy = &workspace.policy;
    let wanted = |path: &Path| {
        let found = Language::from_path(path);
        found.is_some_and(|l| languages.is_empty() || languages.iter().any(|w| w.covers(l)))
    };
    let mut files = Vec::new();
    let mut skipped = Skipped::default();
    let mut pending = vec![start(workspace, top)?];
    while let Some(mut dir) = pending.pop() {
        let Ok(entries) = fs::read_dir(&dir.path) else {
            skipped.unreadable += 1;
            continue;
        };
        let mut entries: Vec<(OsString, DirEntry)> =
            entries.flatten().map(|e| (e.file_name(), e)).collect();
        // Sorted, so that a walk cut short by the file limit is repeatable.
        entries.sort_unstable_by(|(a, _), (b, _)| a.cmp(b));
        // The listing tells whether there are rules to read, at no extra cost.
        let has = |file: &str| entries.iter().any(|(name, _)| name == file);
        if has(".gitignore") {
            dir.ignores.extend(gitignore(&dir.path));
        }
        // The rules of the workspace directory are part of the policy already.
        if policy.local_file().is_some_and(has) && dir.path != workspace.root() {
            let shown = dir.shown("");
            dir.rules.extend(policy.rules_of(&dir.path, &shown)?);
        }
        let dir_name = dir.path.file_name().unwrap_or_default().to_string_lossy();
        let mut subdirectories = Vec::new();
        for (name, entry) in entries {
            let Ok(kind) = entry.file_type() else {
                skipped.unreadable += 1;
                continue;
            };
            let name = name.to_string_lossy();
            let suspicious = dir.suspicious || is_denied_unless_source(&name);
            if is_always_denied_in(&dir_name, &name)
                || (suspicious && !kind.is_dir() && !is_source(Path::new(&*name)))
            {
                // Every repository has a `.git`. Counting it would only be noise.
                skipped.denied += usize::from(!name.eq_ignore_ascii_case(".git"));
                continue;
            }
            let is_wanted = kind.is_dir() || kind.is_symlink() || wanted(Path::new(&*name));
            if !is_wanted && policy.denies_nothing() && dir.rules.is_empty() {
                // Most entries end here, before a path is put together for them.
                continue;
            }
            let path = entry.path();
            let relative = dir.relative.join(&*name);
            let place = Place {
                absolute: &path,
                relative: &relative,
                is_dir: kind.is_dir(),
            };
            let is_denied = policy.denying_pattern(place).is_some()
                || dir.rules.iter().any(|r| r.denying_pattern(place).is_some());
            if is_denied {
                skipped.denied += 1;
            } else if !is_wanted
                || policy.skips(place, &name)
                || dir.rules.iter().any(|r| r.ignores(place))
                || is_gitignored(&dir.ignores, &path, kind.is_dir())
            {
                // Not source code, or not of interest.
            } else if kind.is_symlink() {
                skipped.symlinks += 1;
            } else if kind.is_dir() {
                subdirectories.push(Pending {
                    prefix: format!("{}{name}/", dir.prefix),
                    ignores: dir.ignores.clone(),
                    rules: dir.rules.clone(),
                    path,
                    relative,
                    suspicious,
                });
            } else if files.len() >= policy.max_files {
                skipped.file_limit_reached = true;
                pending.clear();
                subdirectories.clear();
                break;
            } else if kind.is_file() {
                files.push(Target {
                    shown: dir.shown(&name),
                    path,
                    relative,
                    is_dir: false,
                });
            }
        }
        pending.extend(subdirectories.into_iter().rev());
    }
    files.sort_by(|a, b| a.shown.cmp(&b.shown));
    Ok((files, skipped))
}

fn start(workspace: &Workspace, top: &Target) -> Result<Pending> {
    // `.gitignore` files between the root and the start apply too. Nothing above the root is read.
    let inside = top.path.starts_with(workspace.root());
    let above = top.path.ancestors().skip(1);
    let mut above: Vec<&Path> = above
        .take_while(|dir| inside && dir.starts_with(workspace.root()))
        .collect();
    above.reverse();
    let prefix = match top.shown.as_str() {
        "." => String::new(),
        shown => format!("{}/", shown.trim_end_matches('/')),
    };
    Ok(Pending {
        path: top.path.clone(),
        relative: top.relative.clone(),
        prefix,
        suspicious: top
            .relative
            .iter()
            .any(|n| is_denied_unless_source(&n.to_string_lossy())),
        ignores: above.into_iter().filter_map(gitignore).collect(),
        rules: workspace.rules_above(&top.path, &top.relative)?,
    })
}

/// Reads `.gitignore` through the hardened reader: a repository may commit it as a link or pipe.
fn gitignore(dir: &Path) -> Option<Arc<Gitignore>> {
    let bytes = reader::read_regular_file(&dir.join(".gitignore"), GITIGNORE_BYTES).ok()?;
    let mut builder = GitignoreBuilder::new(dir);
    for line in String::from_utf8_lossy(&bytes).lines() {
        // Git skips lines it does not understand as well.
        let _ = builder.add_line(None, line);
    }
    builder.build().ok().map(Arc::new)
}

/// The closest `.gitignore` with an opinion decides.
fn is_gitignored(ignores: &[Arc<Gitignore>], path: &Path, is_dir: bool) -> bool {
    let mut verdicts = ignores.iter().rev().map(|g| g.matched(path, is_dir));
    verdicts
        .find(|m| !m.is_none())
        .is_some_and(|m| m.is_ignore())
}
