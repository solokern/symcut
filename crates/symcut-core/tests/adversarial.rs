//! Input made to be slow. Each of these once took seconds, or grew with the square of its size.

#![allow(
    clippy::unwrap_used,
    reason = "a test should stop at the first surprise"
)]

use std::{
    fs,
    sync::{
        Mutex, PoisonError,
        atomic::{AtomicUsize, Ordering},
    },
    time::{Duration, Instant},
};
use symcut_core::{
    FileRefs, LocalRules, PathList, Policy, RefKind, Separator, SourceOutline, Workspace,
};
use tempfile::TempDir;

const LIMIT: Duration = Duration::from_millis(if cfg!(debug_assertions) { 2_000 } else { 50 });

fn project(file: &str, text: &str) -> (TempDir, Workspace) {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join(file), text).unwrap();
    let workspace = Workspace::open(Some(dir.path()), Policy::default()).unwrap();
    (dir, workspace)
}

/// The best of five, so that a busy machine does not fail the test.
fn timed<T>(what: &str, run: impl Fn() -> T) -> T {
    within(LIMIT, what, run)
}

fn within<T>(limit: Duration, what: &str, run: impl Fn() -> T) -> T {
    measured(limit, what, run).0
}

/// Also tells how long it took. One at a time, because tests run side by side and some of these keep
/// every core busy.
fn measured<T>(limit: Duration, what: &str, run: impl Fn() -> T) -> (T, Duration) {
    static ALONE: Mutex<()> = Mutex::new(());
    let _turn = ALONE.lock().unwrap_or_else(PoisonError::into_inner);
    let mut fastest = Duration::MAX;
    for _ in 0..5 {
        let start = Instant::now();
        let result = run();
        fastest = fastest.min(start.elapsed());
        if fastest < limit {
            return (result, fastest);
        }
    }
    unreachable!("{what} took {fastest:?}, the limit is {limit:?}")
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

/// How often rules were read. Only one test has a file with some.
static RULES_READ: AtomicUsize = AtomicUsize::new(0);

/// A project in which every directory may bring rules, as it is for the command.
fn project_with_rules() -> (TempDir, Workspace) {
    let (dir, workspace) = project("a.rs", "fn a() {}\n");
    for name in ["a", "b"] {
        fs::create_dir(dir.path().join(name)).unwrap();
    }
    let policy = Policy::default().deny(None, ["keys/", "*.pb.go"]).unwrap();
    let policy = policy.local_rules(".rules", |text| {
        RULES_READ.fetch_add(1, Ordering::Relaxed);
        let deny = text.lines().map(str::to_owned).collect();
        Ok(LocalRules {
            deny,
            ..LocalRules::default()
        })
    });
    (dir, workspace.with_policy(policy))
}

/// As many lines as a list can hold, or a part of them where the code is not optimized.
const LINES: usize = if cfg!(debug_assertions) { 600 } else { 18_000 };
/// Ten seconds and more before. Half of one on a laptop now, so this leaves room for slow machines.
const LIST_LIMIT: Duration = Duration::from_secs(if cfg!(debug_assertions) { 4 } else { 2 });

#[test]
fn long_paths_cost_no_more_than_short_ones() {
    let (dir, workspace) = project_with_rules();
    let root = fs::canonicalize(dir.path()).unwrap();
    let name = root.file_name().unwrap().to_str().unwrap();
    // The names in a path are always read. This path has as many as fit, and the first is missing.
    let mut limit = LIST_LIMIT;
    // Each of the others once had every directory on its way looked up, several times over.
    for way in [
        "x/",
        "/",
        // These exist. An `x` in front of each of them once hid that from this test.
        "a.rs/b/",
        "a/../",
        "a/../b/../",
        "./",
        &format!("../{name}/"),
    ] {
        let long = way.repeat(880 / way.len());
        let list: Vec<_> = (0..LINES).map(|i| format!("{long}{i}.rs")).collect();
        let list = PathList::read(list.join("\n").as_bytes(), Separator::Newline).unwrap();
        let (report, time) = measured(limit, way, || {
            workspace.outline_listed(&list, &[], |_| false)
        });
        if way == "x/" {
            limit = limit.min(time * 2);
        }
        let refused = report.errors.len() + report.skipped.denied;
        let expected = if way == "/" { (0, LINES) } else { (LINES, 0) };
        assert_eq!((report.skipped.missing, refused), expected, "{way}");
    }
}

#[test]
fn a_deep_directory_is_looked_up_once_for_all_its_files() {
    let (dir, workspace) = project_with_rules();
    // As deep as a path can lead to on every system.
    let depth = (1_000 - fs::canonicalize(dir.path()).unwrap().as_os_str().len()) / 2;
    let deep = "a/".repeat(depth - 10);
    fs::create_dir_all(dir.path().join(&deep)).unwrap();
    fs::write(dir.path().join(&deep).join("b.rs"), "fn b() {}\n").unwrap();
    fs::write(dir.path().join("a/a/.rules"), "1.rs\n").unwrap();
    let outline = |limit, start: &str| {
        let list: Vec<_> = (0..LINES / 2)
            .map(|i| format!("{start}{deep}{i}.rs\n{start}{deep}b.rs"))
            .collect();
        let list = PathList::read(list.join("\n").as_bytes(), Separator::Newline).unwrap();
        measured(limit, &format!("{start}deep"), || {
            let before = RULES_READ.load(Ordering::Relaxed);
            let report = workspace.outline_listed(&list, &[], |_| false);
            (report, RULES_READ.load(Ordering::Relaxed) - before)
        })
    };
    // With the first name missing only the names are read, which tells how fast this machine is. The
    // directories take up to as long again, and five times as long when they are not remembered.
    let (_, time) = outline(LIST_LIMIT, "x/");
    let ((report, reads), _) = outline(LIST_LIMIT.min(time * 4), "");
    // Once for each thread and chunk of the list, not for each line.
    assert!(reads < LINES / 10, "the rules were read {reads} times");
    assert_eq!(
        (report.files.len(), report.skipped.missing),
        (1, LINES / 2 - 1)
    );
    assert_eq!(report.errors.len(), 1, "{:?}", report.errors);
}

#[test]
fn a_path_as_long_as_a_list_is_read_once() {
    let (_dir, workspace) = project_with_rules();
    let size = if cfg!(debug_assertions) {
        1 << 20
    } else {
        15 << 20
    };
    for (start, way, end, errors) in [
        ("", "x/", "a.rs", 0),
        ("", "a/../", "b.rs", 0),
        ("", "a/../", "../b.rs", 1),
        ("", "/", ".env", 1),
        ("keys/", "x/", "a.rs", 1),
        (".claude/worktrees/w/", ".claude/worktrees/w/", "a.rs", 0),
    ] {
        let path = format!("{start}{}{end}", way.repeat(size / way.len()));
        let list = PathList::read(path.as_bytes(), Separator::Newline).unwrap();
        let report = within(LIST_LIMIT, way, || {
            workspace.outline_listed(&list, &[], |_| false)
        });
        assert_eq!(report.errors.len(), errors, "{start}{way}{end}");
        assert_eq!(report.skipped.missing, 1 - errors, "{start}{way}{end}");
    }
}

#[test]
fn many_uses_before_a_definition_on_one_line_are_read_once() {
    // White space at the start of the line was once skipped again for each of them.
    let uses = "x(); ".repeat(200_000);
    let text = format!("{}var a = 0; {uses}function x() {{}}", " ".repeat(200_000));
    let found = refs("bundle.js", &text, "x").refs;
    assert_eq!((found.len(), found[0].kind), (1, RefKind::Definition));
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
