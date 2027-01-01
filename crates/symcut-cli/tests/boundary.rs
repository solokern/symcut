//! What the command refuses to follow or to open, with and without `--root`, and whether a path is
//! named or comes from a list.

#![allow(
    clippy::unwrap_used,
    reason = "a test should stop at the first surprise"
)]

mod common;

use common::Project;
use std::os::unix::fs::symlink;

const LEAK: &str = "pub fn secret_token() { let s = \"TOPSECRET_XYZ\"; }\n";

/// Every command that takes a path, applied to `path`.
fn commands(path: &str) -> [Vec<&str>; 3] {
    [
        vec!["slice", path, "secret_token"],
        vec!["outline", path],
        vec!["refs", "secret_token", path],
    ]
}

/// The exit code of each command that takes a path, with and without `--root`. A refusal must not
/// print anything from the file.
fn assert_all(project: &Project, dir: &str, path: &str, code: i32) {
    for command in commands(path) {
        for root in [&[][..], &["--root", "."], &["--json"]] {
            let args = [&command[..], root].concat();
            let run = project.run_in(dir, &args);
            assert_eq!(run.code, code, "{dir}: {args:?}: {}{}", run.out, run.err);
            let text = run.out.replace("\"symbol\":\"secret_token\"", "");
            assert_eq!(text.contains("secret_token"), code == 0, "{args:?}: {text}");
        }
    }
    // A list is no way around any of it.
    for command in [&["outline"][..], &["refs", "secret_token"]] {
        for (list, null) in [
            (format!("{path}\n"), None),
            (format!("{path}\0"), Some("-0")),
        ] {
            let args = [command, &["--files-from", "-"], null.as_slice()].concat();
            let run = project.pipe_in(dir, &args, std::iter::once(list.into_bytes()));
            assert_eq!(run.code, code, "{dir}: {path}: {args:?}: {}", run.err);
            assert_eq!(run.out.contains("secret_token"), code == 0, "{path}");
        }
    }
}

#[test]
fn no_command_follows_a_symlink_or_leaves_the_directory() {
    let project = Project::new(&[
        ("outside.rs", LEAK),
        ("outside/file.rs", LEAK),
        ("repo/.git/HEAD", ""),
        ("repo/src/file.rs", LEAK),
        ("plain/src/file.rs", LEAK),
    ]);
    // In a repository and in a directory that is none.
    for dir in ["repo", "plain"] {
        let link = |to: &str, name: &str| {
            symlink(to, project.path(dir).join(name)).unwrap();
        };
        let absolute = project.path("outside.rs");
        link(absolute.to_str().unwrap(), "leak.rs");
        link("../outside", "sub_link");
        link("src/file.rs", "inner.rs");
        link("src", "inner");
        link("../gone.rs", "broken.rs");
        for path in [
            "leak.rs",
            "./leak.rs",
            "sub_link",
            "sub_link/file.rs",
            "sub_link/../outside.rs",
            "src/../sub_link/file.rs",
            "inner.rs",
            "inner/file.rs",
            "broken.rs",
            "../outside.rs",
            "../missing.rs",
            absolute.to_str().unwrap(),
        ] {
            assert_all(&project, dir, path, 3);
        }
        let here = project.path(dir).join("src/file.rs");
        for path in [
            "src/file.rs",
            "./src/../src/file.rs",
            here.to_str().unwrap(),
        ] {
            assert_all(&project, dir, path, 0);
        }
        // Another directory has to be asked for.
        let root = project.path("outside");
        let args = ["outline", "file.rs", "--root", root.to_str().unwrap()];
        assert_eq!(project.run_in(dir, &args).code, 0);
    }
}

#[test]
fn agents_can_work_in_their_worktrees_and_not_beside_them() {
    for home in [".claude", ".codex", ".gemini"] {
        let worktree = format!("{home}/worktrees/wt1");
        let project = Project::new(&[]);
        for file in [
            "src/file.rs",
            ".env",
            "auth.json",
            ".ssh/id_rsa",
            "../../settings.json",
            "../../file.rs",
            "../loose.rs",
            "../wt2/file.rs",
        ] {
            // Made first, so that `..` leads somewhere.
            std::fs::create_dir_all(project.path(&worktree)).unwrap();
            project.write(&format!("{worktree}/{file}"), LEAK);
            let code = if file == "src/file.rs" { 0 } else { 3 };
            assert_all(&project, &worktree, file, code);
            assert_all(&project, ".", &format!("{worktree}/{file}"), code);
        }
        for path in [home, &format!("{home}/worktrees"), ".claude.json"] {
            assert_all(&project, ".", path, 3);
        }
        for args in [
            &["outline", &worktree][..],
            &["refs", "secret_token", &worktree],
            &["outline", "src", "--root", &worktree],
        ] {
            let run = project.run(args);
            assert_eq!(run.code, 0, "{args:?}: {}", run.err);
        }
        for args in [&["outline", "."][..], &["refs", "secret_token"]] {
            let run = project.run_in(&worktree, args);
            assert!(run.out.contains("src/file.rs"), "{args:?}: {}", run.err);
        }
        for root in [home, &format!("{home}/worktrees")] {
            assert_eq!(project.run(&["outline", ".", "--root", root]).code, 3);
            assert_eq!(project.run_in(root, &["outline", "."]).code, 3);
        }
    }
}
