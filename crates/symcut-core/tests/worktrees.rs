//! The one exception to the security floor: worktrees that coding agents keep next to their logins.

#![allow(
    clippy::unwrap_used,
    reason = "a test should stop at the first surprise"
)]

mod common;

use common::{LEAK, Project, slice};
use std::{fs, os::unix::fs::symlink};
use symcut_core::{Policy, Workspace};

#[test]
fn worktrees_of_agents_are_readable_and_nothing_around_them_is() {
    for home in [".claude", ".codex", ".gemini"] {
        let inside = |rest: &str| format!("{home}/worktrees/wt1/{rest}");
        let allowed = [
            inside("a.rs"),
            inside("src/deep/a.rs"),
            inside("src/../a.rs"),
        ];
        let refused = [
            format!("{home}/settings.json"),
            format!("{home}/auth.json"),
            format!("{home}/oauth_creds.json"),
            format!("{home}/a.rs"),
            format!("{home}/worktrees.rs"),
            format!("{home}/other/wt1/a.rs"),
            // Right in `worktrees/`, so not in a worktree. Missing or not makes no difference.
            format!("{home}/worktrees/loose.rs"),
            format!("{home}/worktrees/missing.rs"),
            format!("{home}/worktrees/.env/a.rs"),
            inside(".env"),
            inside(".env.missing"),
            inside("auth.json"),
            inside(".ssh/id_rsa"),
            inside(".claude.json"),
            inside(&format!("{home}/settings.json")),
            // Out of the worktree and back in, or into the next one.
            inside("../../settings.json"),
            inside("../loose.rs"),
            inside("../wt1/a.rs"),
            inside("../wt2/a.rs"),
            format!("{home}/worktrees/../a.rs"),
            format!("{home}/worktrees/./../a.rs"),
        ];
        let exist = refused.iter().filter(|p| !p.contains("missing"));
        let files: Vec<&str> = allowed.iter().chain(exist).map(String::as_str).collect();
        let project = Project::new(&[]);
        fs::create_dir_all(project.path(&inside("src"))).unwrap();
        for file in files {
            project.write(file, LEAK);
        }
        let workspace = project.open(".");
        for path in &allowed {
            assert_eq!(slice(&workspace, path), "OK", "{path}");
            assert_eq!(slice(&workspace, project.path(path)), "OK", "{path}");
        }
        for path in &refused {
            assert_eq!(slice(&workspace, path), "SECRET_DENIED", "{path}");
            let refs = workspace.refs_in("hunter2", &[path], &[]).unwrap();
            assert_eq!(refs.errors[0].code(), "SECRET_DENIED", "{path}");
        }
        for root in [home.to_owned(), format!("{home}/worktrees")] {
            let opened = Workspace::open(Some(&project.path(&root)), Policy::default());
            assert_eq!(opened.unwrap_err().code(), "SECRET_DENIED", "{root}");
            assert_eq!(slice(&workspace, &root), "SECRET_DENIED", "{root}");
        }
        // Walks from above step over them, and one from inside sees source code only.
        assert_eq!(workspace.outline(&["."], &[]).files.len(), 0);
        let worktree = project.open(&format!("{home}/worktrees/wt1"));
        assert_eq!(worktree.outline(&["."], &[]).files.len(), 2);
        assert_eq!(slice(&worktree, "a.rs"), "OK");
        assert_eq!(slice(&worktree, ".env"), "SECRET_DENIED");
        assert_eq!(slice(&worktree, "../../settings.json"), "SECRET_DENIED");
        assert_eq!(slice(&worktree, "../wt2/a.rs"), "OUTSIDE_ROOT");
    }
}

#[test]
fn a_link_does_not_make_a_worktree() {
    let project = Project::new(&[".claude/a.rs", ".claude/worktrees/wt1/a.rs"]);
    symlink(
        project.path(".claude"),
        project.path(".claude/worktrees/up"),
    )
    .unwrap();
    symlink("../..", project.path(".claude/worktrees/wt1/up")).unwrap();
    let workspace = project.open(".");
    for path in ["up", "up/a.rs", "wt1/up/a.rs"] {
        let path = format!(".claude/worktrees/{path}");
        assert_eq!(slice(&workspace, &path), "SYMLINK_REFUSED", "{path}");
    }
    for root in ["up", "wt1/up"] {
        let root = project.path(&format!(".claude/worktrees/{root}"));
        let opened = Workspace::open(Some(&root), Policy::default());
        assert_eq!(opened.unwrap_err().code(), "SECRET_DENIED", "{root:?}");
    }
}
