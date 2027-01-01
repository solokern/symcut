//! Judges paths by the names in them, without looking at the disk.

use crate::{
    Error, Language, Result,
    policy::denylist::{
        WORKTREE_PARENTS, is_always_denied_in, is_denied_unless_source, is_worktree_parent,
    },
};
use std::{
    borrow::Cow,
    path::{Component, Path, PathBuf},
};

/// True for files that tier 2 of the denylist lets through.
pub(crate) fn is_source(path: &Path) -> bool {
    Language::from_path(path).is_some_and(Language::may_name_secrets)
}

/// Tier 1 of the denylist, for every name in an absolute path.
pub(crate) fn refuse_always_denied(path: &Path, shown: &str) -> Result<()> {
    let mut directory = Cow::Borrowed("");
    let mut names = names(path);
    loop {
        let from_here = names.clone();
        let Some(name) = names.next() else {
            return Ok(());
        };
        if is_always_denied_in(&directory, &name) && !leads_into_worktree(from_here, path) {
            return Err(Error::SecretDenied {
                path: shown.to_owned(),
            });
        }
        directory = name;
    }
}

/// True when `names`, the last ones of `path`, begin with an agent's directory that is only passed
/// on the way into a worktree. A file right in `worktrees/` is not in one, and to tell it from a
/// worktree is the one question here that the disk has to answer.
fn leads_into_worktree<'a>(mut names: impl Iterator<Item = Cow<'a, str>>, path: &Path) -> bool {
    let (Some(home), Some(parent), Some(_worktree)) = (names.next(), names.next(), names.next())
    else {
        return false;
    };
    is_worktree_parent(&home, &parent) && (names.next().is_some() || path.is_dir())
}

/// True when a `..` in `path` steps out of an agent's worktree, back to where its logins are.
pub(crate) fn leaves_worktree(path: &Path) -> bool {
    let mut at = PathBuf::new();
    path.components().any(|component| {
        step(&mut at, component);
        component == Component::ParentDir && WORKTREE_PARENTS.iter().any(|p| at.ends_with(p))
    })
}

/// Tier 2 of the denylist, for every name in `path`.
pub(crate) fn refuse_unless_source(path: &Path, shown: &str) -> Result<()> {
    if !is_source(path) && names(path).any(|n| is_denied_unless_source(&n)) {
        return Err(Error::SecretDenied {
            path: shown.to_owned(),
        });
    }
    Ok(())
}

fn names(path: &Path) -> impl Iterator<Item = Cow<'_, str>> + Clone {
    path.components().filter_map(|c| match c {
        Component::Normal(name) => Some(name.to_string_lossy()),
        _ => None,
    })
}

/// Resolves `.` and `..` by name.
pub(crate) fn normalize(path: &Path) -> PathBuf {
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

/// What is left of `path` after the names it has in common with `base`.
pub(crate) fn after_common(base: &Path, path: &Path) -> PathBuf {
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
