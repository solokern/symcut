//! Input made to be slow. Each of these once took seconds, or grew with the square of its size.

#![allow(
    clippy::unwrap_used,
    reason = "a test should stop at the first surprise"
)]

use std::{
    fs,
    time::{Duration, Instant},
};
use symcut_core::{FileRefs, PathList, Policy, RefKind, Separator, SourceOutline, Workspace};
use tempfile::TempDir;

const LIMIT: Duration = Duration::from_millis(if cfg!(debug_assertions) { 2_000 } else { 50 });

fn project(file: &str, text: &str) -> (TempDir, Workspace) {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join(file), text).unwrap();
    let workspace = Workspace::open(Some(dir.path()), Policy::default()).unwrap();
    (dir, workspace)
}

/// The best of three, so that a busy machine does not fail the test.
fn timed<T>(what: &str, run: impl Fn() -> T) -> T {
    within(LIMIT, what, run)
}

fn within<T>(limit: Duration, what: &str, run: impl Fn() -> T) -> T {
    let mut fastest = Duration::MAX;
    for _ in 0..3 {
        let start = Instant::now();
        let result = run();
        fastest = fastest.min(start.elapsed());
        if fastest < limit {
            return result;
        }
    }
    unreachable!("{what} took {fastest:?}")
}

fn outline(file: &str, text: &str) -> SourceOutline {
    let (_dir, workspace) = project(file, text);
    let start = text.get(..text.len().min(20)).unwrap_or_default();
    let mut report = timed(&format!("{file}: {start:?}"), || {
        workspace.outline(&[file], &[])
    });
    assert!(report.errors.is_empty(), "{:?}", report.errors);
    report.files.remove(0).outline
}

fn refs(file: &str, text: &str, name: &str) -> FileRefs {
    let (_dir, workspace) = project(file, text);
    let mut report = timed(file, || workspace.refs(name, &[]).unwrap());
    report.files.remove(0)
}

#[test]
fn brackets_that_never_close_are_given_up_on() {
    for (file, line) in [
        ("a.cpp", "template <\n"),
        ("b.cpp", "int a<\n"),
        ("c.c", "struct a\n"),
        ("d.java", "@A(\n"),
        ("e.c", "static\n"),
        ("f.c", "int a(\n"),
        ("g.kt", "fun a(\n"),
        ("h.sh", "a() {\n"),
        ("i.c", "typedef struct {\n"),
        ("j.sh", "cat <<A\n"),
    ] {
        outline(file, &line.repeat(20_000));
    }
}

#[test]
fn blank_lines_are_not_read_twice() {
    let blank = "\n".repeat(20_000);
    outline("a.kt", &format!("{}{blank}", "val a\n".repeat(200)));
    outline("b.c", &format!("int a\n{blank}").repeat(10));
}

#[test]
fn what_follows_is_still_found() {
    let text = format!(
        "{}int found(int b) {{\n  return b;\n}}\n",
        "int a<\n".repeat(300)
    );
    let names: Vec<_> = outline("a.cpp", &text)
        .symbols
        .into_iter()
        .map(|s| s.name)
        .collect();
    assert!(names.iter().any(|n| n == "found"), "{names:?}");
}

#[test]
fn a_minified_line_is_not_classified_word_by_word() {
    let text = format!("var x = 0; {}", "x();".repeat(200_000));
    assert!(outline("min.js", &text).partial);
    let found = refs("min.js", &text, "x").refs;
    assert_eq!(found.len(), 1, "one entry per line");
    assert_eq!(found[0].kind, RefKind::Definition);
}

#[test]
fn many_lines_with_the_name_are_still_told_apart() {
    let text = format!("function x() {{\n{}}}\n", "  x();\n".repeat(20_000));
    let found = refs("many.js", &text, "x").refs;
    assert_eq!(found.len(), 20_001);
    assert_eq!(found[0].kind, RefKind::Definition);
    let is_use = |kind| kind == RefKind::Reference;
    assert!(found[1..].iter().all(|r| is_use(r.kind) && r.within == "x"));
}

#[test]
fn long_paths_to_nowhere_cost_no_more_than_short_ones() {
    let (_dir, workspace) = project("a.rs", "fn a() {}\n");
    // Each of these once had every directory on its way looked up, several times over.
    for (way, count) in [
        ("a/", 4_000),
        ("a/../", 4_000),
        ("/", 4_000),
        ("a.rs/", 4_000),
    ] {
        let way = way.repeat(800 / way.len());
        let list: Vec<_> = (0..count).map(|i| format!("x{way}{i}.rs")).collect();
        let list = PathList::read(list.join("\n").as_bytes(), Separator::Newline).unwrap();
        // It took ten seconds, so this leaves room for slow machines.
        let limit = Duration::from_secs(3);
        let report = within(limit, &format!("{way:.10}"), || {
            workspace.outline_listed(&list, &[], |_| false)
        });
        assert_eq!(report.skipped.missing, count, "{:?}", report.errors);
    }
}

#[test]
fn a_directory_that_is_listed_often_is_not_walked_at_all() {
    let (dir, workspace) = project("a.rs", "fn a() {}\n");
    for i in 0..200 {
        fs::write(dir.path().join(format!("{i}.rs")), "fn a() {}\n").unwrap();
    }
    let list = PathList::read(".\n./\n".repeat(10_000).as_bytes(), Separator::Newline).unwrap();
    let report = within(Duration::from_secs(4), "directories", || {
        workspace.outline_listed(&list, &[], |_| false)
    });
    assert_eq!((report.files.len(), report.skipped.unreadable), (0, 20_000));
}
