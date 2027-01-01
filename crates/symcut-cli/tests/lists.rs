//! `--files-from`, and outlines that stop before the last file.

#![allow(
    clippy::unwrap_used,
    reason = "a test should stop at the first surprise"
)]

mod common;

use common::{Project, Run};

const LISTED: [&str; 3] = ["outline", "--files-from", "-"];

fn changed() -> Project {
    Project::new(&[
        ("src/a.rs", "pub fn load() {}\n"),
        ("src/b.rs", "fn b() { load() }\n"),
        ("src/c d.rs", "fn c() { load() }\n"),
        ("README.md", "load\n"),
    ])
}

#[test]
fn a_diff_can_be_piped_in() {
    let project = changed();
    let diff = b"src/b.rs\nREADME.md\nsrc/deleted.rs\n";
    let run = project.pipe(&LISTED, diff);
    let expected = "src/b.rs (1 lines, rust)\n 1 fn b()\nskipped 1 missing\n";
    assert_eq!(
        (run.code, run.out.as_str(), run.err.as_str()),
        (0, expected, "")
    );
    let run = project.pipe(&["refs", "load", "--files-from", "-"], diff);
    let expected =
        "src/b.rs\n 1 [b] fn b() { load() }\n1 found, 1 files searched, skipped 1 missing\n";
    assert_eq!((run.code, run.out.as_str()), (0, expected));
    // Names with spaces and line breaks, as `git diff -z` writes them.
    for null in ["-0", "--null"] {
        let run = project.pipe(&[&LISTED[..], &[null]].concat(), b"src/c d.rs\0src/a.rs\0");
        assert_eq!(run.code, 0, "{}", run.err);
        assert_eq!(run.out.matches("(1 lines, rust)").count(), 2);
    }
    let run = project.pipe(&LISTED, b"src/c d.rs\0src/a.rs\0");
    assert_eq!(run.code, 2);
    assert!(run.err.contains("INVALID_LIST"), "{}", run.err);
    // From a file, which has to be inside like any other.
    project.write("sub/changed.txt", "src/a.rs\n");
    let run = project.run(&["outline", "--files-from", "sub/changed.txt"]);
    assert_eq!(run.out, "src/a.rs (1 lines, rust)\n 1 pub fn load()\n");
    for (list, code) in [("../changed.txt", 3), (".env", 3), ("gone.txt", 1)] {
        let run = project.run_in("sub", &["refs", "load", "--files-from", list]);
        assert_eq!((run.code, run.out.as_str()), (code, ""), "{list}");
    }
}

#[test]
fn nothing_changed_is_an_answer() {
    let project = changed();
    for list in [&b""[..], b"\n", b"README.md\n", b"deleted.rs\n"] {
        let run = project.pipe(&LISTED, list);
        assert_eq!((run.code, run.err.as_str()), (0, ""), "{list:?}");
        let run = project.pipe(&["refs", "load", "--files-from", "-"], list);
        assert_eq!((run.code, run.err.as_str()), (0, ""), "{list:?}");
        assert!(run.out.starts_with("0 found, 0 files searched"));
    }
    let json = project
        .pipe(&[&LISTED[..], &["--json"]].concat(), b"")
        .json();
    assert_eq!(json["files"].as_array().map(Vec::len), Some(0));
    // Something was searched and not found.
    let run = project.pipe(&["refs", "gone", "--files-from", "-"], b"src/a.rs\n");
    assert_eq!(run.code, 1);
}

#[test]
fn a_refusal_in_a_list_is_loud_and_hides_nothing_else() {
    let run = changed().pipe(&LISTED, b".env\nsrc/a.rs\n../x.rs\n");
    assert_eq!(run.code, 3);
    assert!(run.out.contains("pub fn load()"), "{}", run.out);
    assert_eq!(
        run.err,
        "symcut: SECRET_DENIED: .env is on the built-in secret denylist\n\
         symcut: OUTSIDE_ROOT: ../x.rs is outside the root\n"
    );
}

#[test]
fn padding_does_not_turn_a_refusal_into_a_missing_file() {
    let project = changed();
    project.write("sub/a.rs", "pub fn load() {}\n");
    project.write(".env", "KEY=1\n");
    let dots = "./".repeat(520);
    for (path, code) in [
        (format!("{dots}.env"), "SECRET_DENIED"),
        (format!("{dots}../outside.rs"), "OUTSIDE_ROOT"),
        (format!("{}etc/passwd", "/".repeat(1024)), "OUTSIDE_ROOT"),
    ] {
        for args in [&LISTED[..], &["refs", "load", "--files-from", "-"]] {
            let run = project.pipe_in("sub", args, std::iter::once(path.clone().into_bytes()));
            assert_eq!(run.code, 3, "{code}: {}", run.out);
            assert!(
                run.err.starts_with(&format!("symcut: {code}: ")),
                "{}",
                run.err
            );
            assert!(!run.out.contains("missing"), "{}", run.out);
        }
    }
}

#[test]
fn an_absolute_path_in_a_deep_root_is_found() {
    let project = Project::new(&[]);
    // Together with itself it is longer than any path on macOS, by itself it is not.
    let mut root = std::fs::canonicalize(project.path(".")).unwrap();
    while root.as_os_str().len() < 510 {
        root.push("d".repeat(99));
    }
    std::fs::create_dir_all(&root).unwrap();
    let file = root.join("file.rs");
    std::fs::write(&file, "fn load() {}\n").unwrap();
    let (root, file) = (root.to_str().unwrap(), file.to_str().unwrap());
    let run = project.pipe(&[&LISTED[..], &["--root", root]].concat(), file.as_bytes());
    assert_eq!(
        (run.code, run.out.as_str()),
        (0, "file.rs (1 lines, rust)\n 1 fn load()\n")
    );
    let refs = ["refs", "load", "--files-from", "-", "--root", root];
    let run = project.pipe(&refs, file.as_bytes());
    assert!(
        run.out.ends_with("1 found, 1 files searched\n"),
        "{}",
        run.out
    );
}

#[test]
fn a_list_and_paths_do_not_mix() {
    let project = changed();
    for args in [
        &["outline", "src", "--files-from", "-"][..],
        &["refs", "load", "src", "--files-from", "-"],
        &["outline", "src", "-0"],
        &["refs", "load", "--null"],
        &["outline", "--files-from"],
    ] {
        assert_eq!(project.run(args).code, 2, "{args:?}");
    }
}

#[test]
fn a_pipe_without_an_end_is_given_up_on() {
    let project = changed();
    for chunk in [&b"src/a.rs\n"[..], b"a", b"../../etc/passwd\n", b".env\n"] {
        let endless = std::iter::repeat_with(|| chunk.repeat(10_000));
        let run = project.pipe_in(".", &LISTED, endless);
        assert_eq!((run.code, run.out.as_str()), (3, ""));
        let limit = "the list of paths is larger than the limit of 16777216 bytes";
        assert_eq!(run.err, format!("symcut: TOO_LARGE: {limit}\n"));
    }
}

/// More files than any outline below has room for.
fn monorepo() -> Project {
    let project = Project::new(&[]);
    for file in 0..3_000 {
        let text =
            format!("pub struct S{file};\nimpl S{file} {{\n    pub fn get(&self) {{}}\n}}\n");
        project.write(&format!("packages/p{:02}/f{file:04}.rs", file / 100), &text);
    }
    project
}

#[test]
fn a_full_outline_says_that_it_stopped_early() {
    let project = monorepo();
    let run = project.run(&["outline", "."]);
    let advice =
        "walk stopped early (try a <subdir>, --files-from -, or raise --budget/--max-lines)";
    let last = format!("… at least 49 files and 800 definitions omitted, {advice}");
    assert_eq!((run.code, run.out.lines().last()), (0, Some(last.as_str())));
    let json = project.run(&["outline", ".", "--json"]).json();
    assert_eq!(json["stopped_early"], true);
    assert!(json["hint"].as_str().unwrap().contains("--files-from"));
    assert_eq!(json["files"].as_array().map(Vec::len), Some(400));

    // Where everything was seen, the output is what it always was.
    let run = project.run(&["outline", "packages/p07"]);
    assert!(!run.out.contains("stopped early"), "{}", run.out);
    let json = project.run(&["outline", "packages/p07", "--json"]).json();
    assert_eq!((json.get("stopped_early"), json.get("hint")), (None, None));
    assert_eq!(json["skipped"].get("missing"), None);
}

#[test]
fn a_budget_holds_and_repeats_in_a_large_repository() {
    let project = monorepo();
    for budget in [100, 250, 1_000, 4_000] {
        let tokens = budget.to_string();
        for form in [&[][..], &["--json"]] {
            let args = [&["outline", ".", "--budget", &tokens], form].concat();
            let Run { code, out, .. } = project.run(&args);
            assert_eq!(code, 0);
            assert!(out.len() <= budget * 4, "{} bytes for {budget}", out.len());
            assert!(out.contains("early"), "{out}");
            assert_eq!(project.run(&args).out, out);
        }
    }
}

#[test]
fn a_budget_holds_when_every_number_is_large() {
    let project = Project::new(&[]);
    // The longest line that a file can start with, and the longest name that leaves room for it.
    let first = "packages/first/longnam.ts";
    project.write(first, &"function f() {}\n".repeat(12_345));
    for file in 0..100 {
        project.write(&format!("src/f{file}.ts"), "function f() {}\n");
    }
    let mut list = format!("{first}\n");
    list.push_str(&"src\n".repeat(1_000));
    list.push_str(&"gone.ts\n".repeat(20_000));
    list.extend((0..100).map(|file| format!("src/f{file}.ts\n")));
    for budget in [100, 120, 200] {
        let tokens = budget.to_string();
        for form in [&[][..], &["--json"]] {
            let args = [&LISTED[..], &["--budget", &tokens], form].concat();
            let run = project.pipe(&args, list.as_bytes());
            assert_eq!(run.code, 0);
            assert!(
                run.out.len() <= budget * 4,
                "{} bytes for {budget}",
                run.out.len()
            );
            assert!(run.out.contains("early"), "{}", run.out);
        }
    }
}

#[test]
fn what_is_shown_is_the_beginning_without_gaps() {
    let long = format!("b{}.rs", "b".repeat(200));
    let names = ["a.rs", &long, "c.rs", "d.rs"];
    let project = Project::new(&names.map(|name| (name, "fn f() {}\n")));
    for form in [&[][..], &["--json"]] {
        // The second one does not fit. The third one would.
        for (budget, shown) in [("125", 1), ("1000", 4)] {
            let run = project.run(&[&["outline", ".", "--budget", budget], form].concat());
            let found = names.map(|name| run.out.contains(name));
            let expected = [0, 1, 2, 3].map(|at| at < shown);
            assert_eq!(found, expected, "{budget} {form:?}: {}", run.out);
        }
        let run = project.run(&["outline", ".", "--budget", "125"]);
        assert!(run.out.contains("… 3 files"), "{}", run.out);
    }
}

#[test]
fn names_that_json_has_to_escape_stay_within_the_budget() {
    let project = Project::new(&[]);
    for file in 0..40 {
        project.write(&format!("{}{file:02}.rs", "\"\\".repeat(20)), "fn f() {}\n");
    }
    for budget in [150, 300, 600] {
        let run = project.run(&["outline", ".", "--json", "--budget", &budget.to_string()]);
        assert!(
            run.out.len() <= budget * 4,
            "{} bytes for {budget}",
            run.out.len()
        );
    }
}

#[test]
fn a_mistake_after_the_last_line_is_still_reported() {
    let project = monorepo();
    let run = project.run(&["outline", ".", "gone.rs", ".env", "--budget", "500"]);
    assert_eq!(run.code, 3);
    assert!(run.err.contains("NOT_FOUND") && run.err.contains("SECRET_DENIED"));
    assert!(run.out.contains("stopped early"));
}
