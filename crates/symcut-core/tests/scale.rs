//! Thousands of files: what is looked at, and in which order.

#![allow(
    clippy::unwrap_used,
    reason = "a test should stop at the first surprise"
)]

mod common;

use common::Project;
use symcut_core::{
    Error, FileOutline, LocalRules, OutlineReport, PathList, Policy, Separator, Workspace,
};

/// 4,000 files in 80 directories. Every tenth file uses what the first one defines.
fn monorepo() -> Project {
    let project = Project::new(&[]);
    for file in 0..4_000 {
        let text = match file {
            0 => "pub fn target() {}\n".to_owned(),
            _ if file % 10 == 0 => format!("fn f{file}() {{ target() }}\n"),
            _ => format!("fn f{file}() {{}}\n"),
        };
        let directory = format!("packages/team{}/module{:02}", file / 1_000, file / 50 % 20);
        project.write(&format!("{directory}/f{file:04}.rs"), &text);
    }
    project
}

fn shown(report: &OutlineReport) -> Vec<&str> {
    report.files.iter().map(|f| f.path.as_str()).collect()
}

/// A workspace where a file called `.stop` cannot be understood, so that going near it is noticed.
fn with_trap(project: &Project, directory: &str) -> Workspace {
    project.write(&format!("{directory}/.stop"), "");
    let trap = |_: &str| Err::<LocalRules, _>("a trap".to_owned());
    let policy = Policy::default().local_rules(".stop", trap);
    project.open(".").with_policy(policy)
}

#[test]
fn a_short_outline_is_the_start_of_the_whole_and_looks_no_further() {
    let project = monorepo();
    let whole = project.open(".").outline(&["."], &[]);
    assert_eq!((whole.files.len(), whole.stopped_early), (4_000, false));
    assert!(shown(&whole).is_sorted());

    // Near the end of the third thousand.
    let workspace = with_trap(&project, "packages/team2/module19");
    for wanted in [1, 64, 65, 400, 1_500] {
        let enough = |files: &[FileOutline]| files.len() >= wanted;
        let first = workspace.outline_until(&["."], &[], enough);
        assert!(first.stopped_early && first.errors.is_empty(), "{wanted}");
        let looked_at = first.files.len();
        assert!((wanted..=2 * wanted + 64).contains(&looked_at), "{wanted}");
        assert!(shown(&whole).starts_with(&shown(&first)), "{wanted}");
        let again = workspace.outline_until(&["."], &[], enough);
        assert_eq!(shown(&again), shown(&first), "{wanted}");
    }
    // The trap works.
    let all = workspace.outline(&["."], &[]);
    assert_eq!(all.errors[0].code(), "INVALID_CONFIG");
    assert!(all.files.is_empty(), "nothing from a walk that failed");
}

#[test]
fn a_failed_walk_takes_back_only_its_own_files() {
    let project = monorepo();
    let workspace = with_trap(&project, "packages/team1/module19");
    let paths = ["packages/team0", "packages/team1", "packages/team2"];
    let report = workspace.outline(&paths, &[]);
    assert_eq!(report.errors.len(), 1);
    assert_eq!(report.files.len(), 2_000);
    assert!(!shown(&report).iter().any(|path| path.contains("team1")));
    let refs = workspace.refs_in("target", &paths, &[]).unwrap();
    assert_eq!((refs.scanned, refs.total()), (2_000, 200));
    // Files that were taken back can still be had through another path, and make room for others.
    let file = "packages/team1/module00/f1000.rs";
    let named = workspace.outline_until(&["packages/team1", file], &[], |f| f.len() >= 900);
    assert_eq!(shown(&named), [file]);
    assert!(!named.stopped_early);
}

#[test]
fn nothing_more_is_claimed_when_the_last_file_was_seen() {
    let project = Project::new(&["a.rs", "b.rs", "c/d.rs"]);
    let workspace = project.open(".");
    let report = workspace.outline_until(&["."], &[], |_| true);
    assert_eq!((report.files.len(), report.stopped_early), (3, false));
}

#[test]
fn named_paths_are_checked_even_when_there_is_enough() {
    let project = monorepo();
    let paths = [
        "packages/team0",
        ".env",
        "gone.rs",
        "packages/team1",
        "../x.rs",
    ];
    let report = project
        .open(".")
        .outline_until(&paths, &[], |files| files.len() > 100);
    let codes: Vec<_> = report.errors.iter().map(Error::code).collect();
    assert_eq!(codes, ["SECRET_DENIED", "NOT_FOUND", "OUTSIDE_ROOT"]);
    assert!(report.stopped_early);
}

#[test]
fn references_come_in_the_same_order_every_time() {
    let project = monorepo();
    let workspace = project.open(".");
    let report = workspace.refs("target", &[]).unwrap();
    assert_eq!((report.scanned, report.total()), (4_000, 400));
    assert_eq!(report.files[0].path, "packages/team0/module00/f0000.rs");
    assert!(report.files.is_sorted_by(|a, b| a.path < b.path));
    for _ in 0..5 {
        assert_eq!(workspace.refs("target", &[]).unwrap().files, report.files);
    }
    // A list of everything finds the same, in the order of the list.
    let whole = workspace.outline(&["."], &[]);
    let everything = shown(&whole).join("\n");
    let list = PathList::read(everything.as_bytes(), Separator::Newline).unwrap();
    let listed = workspace.refs_listed("target", &list, &[]).unwrap();
    assert_eq!(listed.files, report.files);
    let outlined = workspace.outline_listed(&list, &[], |_| false);
    assert_eq!(shown(&outlined), shown(&whole));
}
