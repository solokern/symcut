//! Lists source files below a directory, one at a time, so that a caller who has seen enough can stop.

use crate::{
    Language, Policy, Result, Workspace,
    names::is_source,
    policy::{
        Local, Place,
        denylist::{is_always_denied_in, is_denied_unless_source},
    },
    reader, text,
    trail::Known,
    workspace::Target,
};
use ignore::gitignore::{Gitignore, GitignoreBuilder};
use std::{
    cmp::Ordering,
    ffi::OsString,
    fs::{self, FileType},
    os::unix::ffi::OsStrExt,
    path::{Path, PathBuf},
    sync::Arc,
    vec,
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
    /// Binary, over the size limit, or refused by the operating system. Also a directory in a
    /// [`PathList`](crate::PathList), which names files.
    pub unreadable: usize,
    /// Paths in a [`PathList`](crate::PathList) where nothing is, such as files that a commit deleted.
    pub missing: usize,
    /// The walk or the list stopped at [`Policy::max_files`](crate::Policy::max_files).
    pub file_limit_reached: bool,
}

impl Skipped {
    pub(crate) fn add(&mut self, other: Self) {
        self.denied += other.denied;
        self.symlinks += other.symlinks;
        self.unreadable += other.unreadable;
        self.missing += other.missing;
        self.file_limit_reached |= other.file_limit_reached;
    }
}

/// A directory on the way to the files, and what holds inside it.
struct Directory {
    path: PathBuf,
    relative: PathBuf,
    /// How paths inside are displayed, up to their name.
    prefix: String,
    /// A name on the way here speaks of secrets, so only source code may be read.
    suspicious: bool,
    ignores: Vec<Arc<Gitignore>>,
    /// Rules that this directory and those around it bring along.
    rules: Vec<Arc<Local>>,
}

impl Directory {
    /// How a directory entry is displayed.
    fn shown(&self, name: &str) -> String {
        text::squeeze(&format!("{}{name}", self.prefix))
    }
}

struct Entry {
    name: OsString,
    kind: FileType,
}

impl Entry {
    /// Orders entries so that going into each directory as it comes lists files in path order:
    /// `a.rs` before `a/b.rs`, because `.` comes before `/`.
    fn in_path_order(&self, other: &Self) -> Ordering {
        let (one, two) = (self.name.as_bytes(), other.name.as_bytes());
        let shared = one.len().min(two.len());
        let next = |entry: &Self, name: &[u8]| {
            let end = entry.kind.is_dir().then_some(b'/');
            name.get(shared).copied().or(end)
        };
        let begins = one.get(..shared).cmp(&two.get(..shared));
        begins.then_with(|| next(self, one).cmp(&next(other, two)))
    }
}

/// A directory with the entries that are still to be looked at.
struct Listing {
    directory: Directory,
    /// Its own name, as the denylist wants it.
    name: String,
    entries: vec::IntoIter<Entry>,
}

enum Found {
    Nothing,
    File(Target),
    Directory(Directory),
}

/// Files below a directory, in path order. `languages` narrows them, empty means every language.
///
/// A directory is listed when its turn comes and not before. An error, for a directory that brings
/// rules that cannot be read, is the last item.
pub(crate) struct Walk<'a> {
    workspace: &'a Workspace,
    languages: &'a [Language],
    /// From the top to where the walk is now.
    open: Vec<Listing>,
    /// How many more files the policy allows.
    left: usize,
    pub(crate) skipped: Skipped,
}

impl<'a> Walk<'a> {
    pub(crate) fn new(
        workspace: &'a Workspace,
        top: &Target,
        languages: &'a [Language],
    ) -> Result<Self> {
        let mut walk = Self {
            workspace,
            languages,
            open: Vec::new(),
            left: workspace.policy.max_files,
            skipped: Skipped::default(),
        };
        walk.list(start(workspace, top)?)?;
        Ok(walk)
    }

    fn list(&mut self, mut directory: Directory) -> Result<()> {
        let policy = &self.workspace.policy;
        let Ok(found) = fs::read_dir(&directory.path) else {
            self.skipped.unreadable += 1;
            return Ok(());
        };
        let mut entries = Vec::new();
        // The listing tells whether there are rules to read, at no extra cost.
        let (mut has_gitignore, mut has_rules) = (false, false);
        for entry in found.flatten() {
            let Ok(kind) = entry.file_type() else {
                self.skipped.unreadable += 1;
                continue;
            };
            let name = entry.file_name();
            has_gitignore |= name == ".gitignore";
            has_rules |= policy.local_file().is_some_and(|file| name == file);
            entries.push(Entry { name, kind });
        }
        entries.sort_unstable_by(Entry::in_path_order);
        if has_gitignore {
            directory.ignores.extend(gitignore(&directory.path));
        }
        // The rules of the workspace directory are part of the policy already.
        if has_rules && directory.path != self.workspace.root() {
            let shown = directory.shown("");
            let rules = policy.rules_of(&directory.path, &shown)?;
            directory.rules.extend(rules);
        }
        let name = directory.path.file_name().unwrap_or_default();
        self.open.push(Listing {
            name: name.to_string_lossy().into_owned(),
            directory,
            entries: entries.into_iter(),
        });
        Ok(())
    }
}

impl Iterator for Walk<'_> {
    type Item = Result<Target>;

    fn next(&mut self) -> Option<Self::Item> {
        loop {
            let listing = self.open.last_mut()?;
            let Some(entry) = listing.entries.next() else {
                self.open.pop();
                continue;
            };
            let policy = &self.workspace.policy;
            match listing.judge(&entry, policy, self.languages, &mut self.skipped) {
                Found::Nothing => {}
                Found::File(_) if self.left == 0 => {
                    self.skipped.file_limit_reached = true;
                    self.open.clear();
                }
                Found::File(target) => {
                    self.left -= 1;
                    return Some(Ok(target));
                }
                Found::Directory(directory) => {
                    if let Err(e) = self.list(directory) {
                        self.open.clear();
                        return Some(Err(e));
                    }
                }
            }
        }
    }
}

impl Listing {
    /// Applies every rule to one entry.
    fn judge(
        &self,
        entry: &Entry,
        policy: &Policy,
        languages: &[Language],
        skipped: &mut Skipped,
    ) -> Found {
        let (dir, kind) = (&self.directory, entry.kind);
        let name = entry.name.to_string_lossy();
        let suspicious = dir.suspicious || is_denied_unless_source(&name);
        if is_always_denied_in(&self.name, &name)
            || (suspicious && !kind.is_dir() && !is_source(Path::new(&*name)))
        {
            // Every repository has a `.git`. Counting it would only be noise.
            skipped.denied += usize::from(!name.eq_ignore_ascii_case(".git"));
            return Found::Nothing;
        }
        let is_wanted = kind.is_dir()
            || kind.is_symlink()
            || Language::from_path(Path::new(&*name)).is_some_and(|l| l.is_among(languages));
        if !is_wanted && policy.denies_nothing() && dir.rules.is_empty() {
            // Most entries end here, before a path is put together for them.
            return Found::Nothing;
        }
        let path = dir.path.join(&entry.name);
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
            return Found::Directory(Directory {
                prefix: format!("{}{name}/", dir.prefix),
                ignores: dir.ignores.clone(),
                rules: dir.rules.clone(),
                path,
                relative,
                suspicious,
            });
        } else if kind.is_file() {
            return Found::File(Target {
                shown: dir.shown(&name),
                path,
                relative,
                is_dir: false,
            });
        }
        Found::Nothing
    }
}

fn start(workspace: &Workspace, top: &Target) -> Result<Directory> {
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
    Ok(Directory {
        path: top.path.clone(),
        relative: top.relative.clone(),
        prefix,
        suspicious: top
            .relative
            .iter()
            .any(|n| is_denied_unless_source(&n.to_string_lossy())),
        ignores: above.into_iter().filter_map(gitignore).collect(),
        rules: Known::new(workspace).rules_above(&top.path)?.to_vec(),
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_walk_goes_in_path_order_and_lists_no_directory_early() {
        let dir = tempfile::tempdir().unwrap();
        let files = [
            "a-b/x.rs",
            "a.rs",
            "a/b.rs",
            "a/b/c.rs",
            "a0.rs",
            "b/a.rs",
            "late/z.rs",
        ];
        for file in files {
            let path = dir.path().join(file);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, "").unwrap();
        }
        let workspace = Workspace::open(Some(dir.path()), Policy::default()).unwrap();
        let top = workspace.resolve(".").unwrap();
        let mut walk = Walk::new(&workspace, &top, &[]).unwrap();
        let mut found: Vec<String> = Vec::new();
        found.extend(walk.by_ref().take(6).map(|file| file.unwrap().shown));
        // Gone before its turn. A walk that had looked ahead would still name what was in it.
        fs::rename(dir.path().join("late/z.rs"), dir.path().join("late/y.rs")).unwrap();
        found.extend(walk.map(|file| file.unwrap().shown));
        let mut expected = files;
        expected.sort_unstable();
        assert_eq!(expected, files);
        expected[6] = "late/y.rs";
        assert_eq!(found, expected);
    }
}
