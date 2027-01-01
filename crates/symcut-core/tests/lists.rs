//! Lists of paths from elsewhere. They pass the same checks as paths that are named.

#![allow(
    clippy::unwrap_used,
    reason = "a test should stop at the first surprise"
)]

mod common;

use common::{Project, slice};
use std::{fs, io, os::unix::fs::symlink};
use symcut_core::{
    Error, Language, LocalRules, OutlineReport, PathList, Policy, Separator, Workspace,
};

fn list(paths: &[&str]) -> PathList {
    PathList::read(paths.join("\n").as_bytes(), Separator::Newline).unwrap()
}

fn outline(workspace: &Workspace, paths: &[&str]) -> OutlineReport {
    workspace.outline_listed(&list(paths), &[], |_| false)
}

fn shown(report: &OutlineReport) -> Vec<&str> {
    report.files.iter().map(|f| f.path.as_str()).collect()
}

fn codes(errors: &[Error]) -> Vec<&str> {
    errors.iter().map(Error::code).collect()
}

#[test]
fn every_path_in_a_list_is_judged_like_a_named_one() {
    let project = Project::new(&[
        "in/a.rs",
        "in/.env",
        "in/.ssh/key.rs",
        "in/secrets/deploy.sh",
        "in/secrets/plain.rs",
        "in/.claude/worktrees/fix/b.rs",
        "in/.claude/settings.json",
        "in/keys/private.rs",
        "in/sub/hidden.rs",
        "in/sub/open.rs",
        "out.rs",
    ]);
    project.write("in/sub/.deny", "hidden.rs\n");
    symlink(project.path("out.rs"), project.path("in/link.rs")).unwrap();
    symlink(project.path("in/a.rs"), project.path("in/inside.rs")).unwrap();
    symlink(project.path("in/sub"), project.path("in/dir")).unwrap();
    let rules = |text: &str| {
        Ok(LocalRules {
            deny: text.lines().map(str::to_owned).collect(),
            ..LocalRules::default()
        })
    };
    let policy = Policy::default().deny(None, ["keys/"]).unwrap();
    let workspace = project
        .open("in")
        .with_policy(policy.local_rules(".deny", rules));
    let absolute = project.path("out.rs");
    for path in [
        "a.rs",
        "./sub/../a.rs",
        ".env",
        ".ENV",
        ".env.missing",
        ".ssh/key.rs",
        "sub/../.ssh/key.rs",
        "secrets/deploy.sh",
        "secrets/plain.rs",
        ".claude/worktrees/fix/b.rs",
        ".claude/worktrees/fix/../../settings.json",
        ".claude/settings.json",
        "keys/private.rs",
        "keys/missing.rs",
        "sub/hidden.rs",
        "sub/open.rs",
        "link.rs",
        "inside.rs",
        "dir/open.rs",
        "../out.rs",
        "../missing.rs",
        "/etc/hosts",
        absolute.to_str().unwrap(),
    ] {
        let named = slice(&workspace, path);
        let listed = outline(&workspace, &[path]);
        let found = codes(&listed.errors).first().copied().unwrap_or("OK");
        assert_eq!(found, named, "{path}");
        assert_eq!(listed.files.len(), usize::from(named == "OK"), "{path}");
        let refs = workspace.refs_listed("hunter2", &list(&[path]), &[]);
        let refs = refs.unwrap();
        assert_eq!(codes(&refs.errors), codes(&listed.errors), "{path}");
        assert_eq!(refs.total(), listed.files.len(), "{path}");
    }
}

#[test]
fn a_path_too_long_to_open_is_judged_all_the_same() {
    let project = Project::new(&["in/a.rs", "in/.env", "in/d/a.rs", "outside.rs"]);
    symlink(project.path("in/d"), project.path("in/link")).unwrap();
    let policy = Policy::default().deny(None, ["keys/"]).unwrap();
    let workspace = project.open("in").with_policy(policy);
    // Over the limit of macOS, and over the one of Linux.
    for times in [520, 2_100] {
        let dots = "./".repeat(times);
        let deep = "no/".repeat(times);
        for (path, code) in [
            (format!("{dots}.env"), "SECRET_DENIED"),
            (format!("{dots}.env.missing"), "SECRET_DENIED"),
            (format!("{dots}../outside.rs"), "OUTSIDE_ROOT"),
            (format!("{dots}../missing.rs"), "OUTSIDE_ROOT"),
            (
                format!("{}etc/passwd", "/".repeat(2 * times)),
                "OUTSIDE_ROOT",
            ),
            (format!("{dots}link/a.rs"), "SYMLINK_REFUSED"),
            (format!("{dots}keys/a.rs"), "POLICY_DENIED"),
            (format!("{deep}.env"), "SECRET_DENIED"),
            (format!("{deep}.ssh/a.rs"), "SECRET_DENIED"),
            (format!(".ssh/{deep}a.rs"), "SECRET_DENIED"),
            (format!("{deep}my-secrets.yaml"), "SECRET_DENIED"),
            (
                format!("{deep}{}../outside.rs", "../".repeat(times)),
                "OUTSIDE_ROOT",
            ),
            (format!("keys/{deep}a.rs"), "POLICY_DENIED"),
            (format!("link/{deep}a.rs"), "SYMLINK_REFUSED"),
            (format!("{deep}a.rs"), "NOT_FOUND"),
            (format!("{dots}a.rs"), "OK"),
        ] {
            let end = path.get(path.len() - 9..).unwrap();
            let what = format!("{times}: {path:.9}…{end}");
            assert_eq!(slice(&workspace, &path), code, "{what}");
            let listed = outline(&workspace, &[&path]);
            let refs = workspace.refs_listed("hunter2", &list(&[&path]), &[]);
            let refs = refs.unwrap();
            let refused = match code {
                "OK" | "NOT_FOUND" => vec![],
                _ => vec![code],
            };
            assert_eq!(codes(&listed.errors), refused, "{what}");
            assert_eq!(codes(&refs.errors), refused, "{what}");
            let missing = usize::from(code == "NOT_FOUND");
            assert_eq!(listed.skipped.missing, missing, "{what}");
            assert_eq!(listed.files.len(), usize::from(code == "OK"), "{what}");
            assert!(listed.errors.iter().all(|e| e.to_string().len() < 700));
        }
    }
}

#[test]
fn an_absolute_path_does_not_count_the_root_twice() {
    // Two of these do not fit into the longest path of macOS, or of Linux.
    let max = usize::try_from(libc::PATH_MAX).unwrap();
    let project = Project::new(&[]);
    let mut root = fs::canonicalize(project.0.path()).unwrap();
    while root.as_os_str().len() < max * 6 / 10 {
        root.push("d".repeat(100));
    }
    fs::create_dir_all(&root).unwrap();
    let file = root.join("file.rs");
    fs::write(&file, "fn hunter2() {}\n").unwrap();
    let workspace = Workspace::open(Some(&root), Policy::default()).unwrap();
    let paths = [file.to_str().unwrap()];
    assert_eq!(shown(&outline(&workspace, &paths)), ["file.rs"]);
    let refs = workspace.refs_listed("hunter2", &list(&paths), &[]);
    assert_eq!(refs.unwrap().total(), 1);
}

#[test]
fn rules_that_cannot_be_read_are_not_skipped_for_a_list() {
    let project = Project::new(&["bad/a.rs", "a.rs"]);
    project.write("bad/.deny", "?");
    let policy = Policy::default().local_rules(".deny", |_| Err("what?".to_owned()));
    let workspace = project.open(".").with_policy(policy);
    let report = outline(&workspace, &["bad/a.rs", "a.rs"]);
    assert_eq!(codes(&report.errors), ["INVALID_CONFIG"]);
    assert_eq!(shown(&report), ["a.rs"]);
}

#[test]
fn what_a_diff_names_besides_source_code_is_no_mistake() {
    let project = Project::new(&["a.rs", "b.ts", "sub/c.rs", "node_modules/d.js"]);
    project.write("README.md", "hunter2");
    project.write("binary.rs", "\0");
    project.write("large.rs", &" ".repeat(100));
    let workspace = project
        .open(".")
        .with_policy(Policy::default().max_file_bytes(50));
    let paths = [
        "b.ts",
        "a.rs",
        "README.md",
        "deleted.rs",
        "sub",
        "./a.rs",
        "binary.rs",
        "large.rs",
        "node_modules/d.js",
    ];
    let report = outline(&workspace, &paths);
    assert_eq!(codes(&report.errors), [""; 0]);
    assert_eq!(
        shown(&report),
        ["b.ts", "a.rs", "node_modules/d.js"],
        "in the order of the list, each once, and nothing below a directory"
    );
    let skipped = report.skipped;
    assert_eq!((skipped.missing, skipped.unreadable), (1, 3));
    let rust = workspace.outline_listed(&list(&paths), &[Language::Rust], |_| false);
    assert_eq!(shown(&rust), ["a.rs"]);
    let refs = workspace
        .refs_listed("hunter2", &list(&paths), &[])
        .unwrap();
    assert_eq!((refs.scanned, refs.total()), (3, 3));
    assert_eq!(refs.skipped, skipped);
}

#[test]
fn an_empty_list_is_no_mistake() {
    let workspace = Project::new(&["a.rs"]).open(".");
    for text in ["", "\n", "\n\r\n\n"] {
        let list = PathList::read(text.as_bytes(), Separator::Newline).unwrap();
        assert!(list.is_empty());
        let report = workspace.outline_listed(&list, &[], |_| false);
        assert!(report.files.is_empty() && report.errors.is_empty());
        let refs = workspace.refs_listed("hunter2", &list, &[]).unwrap();
        assert_eq!((refs.scanned, refs.errors.len()), (0, 0));
    }
}

#[test]
fn separators_decide_which_names_can_be_listed() {
    let project = Project::new(&["with space.rs", "two\nlines.rs", "a.rs", "é.rs"]);
    let workspace = project.open(".");
    let report = |text: &str, separator| {
        let list = PathList::read(text.as_bytes(), separator)?;
        let report = workspace.outline_listed(&list, &[], |_| false);
        Ok::<_, Error>((report.files.len(), report.skipped.missing))
    };
    let lines = "with space.rs\r\né.rs\ntwo\nlines.rs";
    assert_eq!(report(lines, Separator::Newline).unwrap(), (2, 2));
    let nul = "with space.rs\0é.rs\0two\nlines.rs\0\0a.rs";
    assert_eq!(report(nul, Separator::Nul).unwrap(), (4, 0));
    let mixed_up = report(nul, Separator::Newline).unwrap_err();
    assert_eq!(mixed_up.code(), "INVALID_LIST");
}

#[test]
fn a_list_without_an_end_is_refused() {
    for separator in [Separator::Newline, Separator::Nul] {
        let endless = PathList::read(io::repeat(b'a'), separator);
        assert_eq!(endless.unwrap_err().code(), "TOO_LARGE");
        let fits = io::Read::take(io::repeat(b'\n'), PathList::MAX_BYTES);
        assert!(PathList::read(fits, separator).is_ok());
    }
}

#[test]
fn a_list_stops_at_the_file_limit() {
    let project = Project::new(&["a.rs", "b.rs", "c.rs"]);
    for (max, files) in [(2, vec!["a.rs", "b.rs"]), (3, vec!["a.rs", "b.rs", "c.rs"])] {
        let workspace = project
            .open(".")
            .with_policy(Policy::default().max_files(max));
        let report = outline(&workspace, &["a.rs", "b.rs", "c.rs"]);
        assert_eq!(shown(&report), files);
        assert_eq!(report.skipped.file_limit_reached, max == 2);
    }
}

#[test]
fn many_refusals_are_counted_instead_of_repeated() {
    let project = Project::new(&["a.rs", "out/b.rs"]);
    symlink(project.path("a.rs"), project.path("link.rs")).unwrap();
    let paths = [[".env"; 30], ["link.rs"; 30]].concat();
    let report = outline(&project.open("."), &[&paths[..], &["a.rs"]].concat());
    assert_eq!(codes(&report.errors), ["SECRET_DENIED"; 20]);
    assert_eq!((report.skipped.denied, report.skipped.symlinks), (10, 30));
    assert_eq!(shown(&report), ["a.rs"]);
}

#[test]
fn the_file_with_the_list_is_checked_as_well() {
    let project = Project::new(&["in/a.rs", "in/.env", "in/secrets/list.txt"]);
    project.write("outside.txt", "a.rs\n");
    project.write("in/changed.txt", "a.rs\n");
    symlink(project.path("outside.txt"), project.path("in/link.txt")).unwrap();
    let workspace = project.open("in");
    for (path, code) in [
        ("changed.txt", "OK"),
        ("../outside.txt", "OUTSIDE_ROOT"),
        ("link.txt", "SYMLINK_REFUSED"),
        (".env", "SECRET_DENIED"),
        ("secrets/list.txt", "SECRET_DENIED"),
        ("gone.txt", "NOT_FOUND"),
        (".", "NOT_A_FILE"),
    ] {
        let read = workspace.path_list(path, Separator::Newline);
        assert_eq!(read.map_or_else(|e| e.code(), |_| "OK"), code, "{path}");
    }
    let huge = fs::File::create(project.path("in/huge.txt")).unwrap();
    huge.set_len(PathList::MAX_BYTES + 1).unwrap();
    let read = workspace.path_list("huge.txt", Separator::Nul);
    assert_eq!(read.unwrap_err().code(), "TOO_LARGE");
}
