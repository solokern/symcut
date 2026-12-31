//! Lists source files below a directory.

use crate::{
    Language, Workspace,
    policy::{
        Place,
        denylist::{is_always_denied, is_denied_unless_source},
    },
    reader, text,
    workspace::{Target, is_source},
};
use ignore::gitignore::{Gitignore, GitignoreBuilder};
use std::{
    fs,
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
}

/// Lists files in path order. `languages` narrows the result, empty means every language.
pub(crate) fn source_files(
    workspace: &Workspace,
    top: &Target,
    languages: &[Language],
) -> (Vec<Target>, Skipped) {
    let wanted = |path: &Path| {
        let found = Language::from_path(path);
        found.is_some_and(|l| languages.is_empty() || languages.iter().any(|w| w.covers(l)))
    };
    let mut files = Vec::new();
    let mut skipped = Skipped::default();
    let mut pending = vec![start(workspace, top)];
    while let Some(mut dir) = pending.pop() {
        let Ok(entries) = fs::read_dir(&dir.path) else {
            skipped.unreadable += 1;
            continue;
        };
        dir.ignores.extend(gitignore(&dir.path));
        let mut entries: Vec<_> = entries.flatten().collect();
        // Sorted, so that a walk cut short by the file limit is repeatable.
        entries.sort_by_key(fs::DirEntry::file_name);
        let mut subdirectories = Vec::new();
        for entry in entries {
            let Ok(kind) = entry.file_type() else {
                skipped.unreadable += 1;
                continue;
            };
            let name = entry.file_name().to_string_lossy().into_owned();
            let path = entry.path();
            let relative = dir.relative.join(&name);
            let suspicious = dir.suspicious || is_denied_unless_source(&name);
            let place = Place {
                absolute: &path,
                relative: &relative,
                is_dir: kind.is_dir(),
            };
            let denied = is_always_denied(&name)
                || (suspicious && !kind.is_dir() && !is_source(&path))
                || workspace.policy.denying_pattern(place).is_some();
            if denied {
                // Every repository has a `.git`. Counting it would only be noise.
                skipped.denied += usize::from(!name.eq_ignore_ascii_case(".git"));
            } else if workspace.policy.skips(place, &name)
                || is_gitignored(&dir.ignores, &path, kind.is_dir())
                || (!kind.is_dir() && !wanted(&path))
            {
                // Not source code, or not of interest.
            } else if kind.is_symlink() {
                skipped.symlinks += 1;
            } else if kind.is_dir() {
                subdirectories.push(Pending {
                    prefix: format!("{}{name}/", dir.prefix),
                    ignores: dir.ignores.clone(),
                    path,
                    relative,
                    suspicious,
                });
            } else if files.len() >= workspace.policy.max_files {
                skipped.file_limit_reached = true;
                pending.clear();
                subdirectories.clear();
                break;
            } else if kind.is_file() {
                let shown = text::squeeze(&format!("{}{name}", dir.prefix));
                files.push(Target {
                    path,
                    relative,
                    shown,
                    is_dir: false,
                });
            }
        }
        pending.extend(subdirectories.into_iter().rev());
    }
    files.sort_by(|a, b| a.shown.cmp(&b.shown));
    (files, skipped)
}

fn start(workspace: &Workspace, top: &Target) -> Pending {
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
    Pending {
        path: top.path.clone(),
        relative: top.relative.clone(),
        prefix,
        suspicious: top
            .relative
            .iter()
            .any(|n| is_denied_unless_source(&n.to_string_lossy())),
        ignores: above.into_iter().filter_map(gitignore).collect(),
    }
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
