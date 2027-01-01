//! Output, limits and exit codes of the commands.

#![allow(
    clippy::unwrap_used,
    reason = "a test should stop at the first surprise"
)]

mod common;

use common::Project;

const STORE: &str = "\
pub struct Store {
    items: Vec<u32>,
}

impl Store {
    pub fn open() -> Self {
        Self { items: Vec::new() }
    }

    pub fn len(&self) -> usize {
        self.items.len()
    }
}

pub fn main() {
    println!(\"{}\", Store::open().len());
}
";

fn store() -> Project {
    Project::new(&[("src/store.rs", STORE)])
}

#[test]
fn outline_prints_signatures_and_ranges() {
    let run = store().run(&["outline", "src"]);
    assert_eq!((run.code, run.err.as_str()), (0, ""));
    let expected = "\
src/store.rs (17 lines, rust)
 1-3 pub struct Store
  2 items: Vec<u32>
 5-13 impl Store
  6-8 pub fn open() -> Self
  10-12 pub fn len(&self) -> usize
 15-17 pub fn main()
";
    assert_eq!(run.out, expected);
}

#[test]
fn outline_folds_below_the_depth() {
    let run = store().run(&["outline", "src/store.rs", "--depth", "1"]);
    assert!(run.out.contains(" 5-13 impl Store (+2)\n"), "{}", run.out);
    let json = store()
        .run(&["outline", "src/store.rs", "--depth=1", "--json"])
        .json();
    assert_eq!(json["files"][0]["symbols"][1]["folded"], 2);
    assert_eq!(json["files"][0]["symbols"][1].get("children"), None);
}

#[test]
fn slice_prints_one_definition() {
    let run = store().run(&["slice", "src/store.rs", "Store.len"]);
    let expected = "\
src/store.rs:10-12 method Store.len
    pub fn len(&self) -> usize {
        self.items.len()
    }
";
    assert_eq!((run.code, run.out.as_str()), (0, expected));
    let run = store().run(&["slice", "src/store.rs", "Store"]);
    assert!(run.out.ends_with("also: 5-13 impl Store\n"), "{}", run.out);
    let run = store().run(&["slice", "src/store.rs", "main", "--context", "1"]);
    assert!(
        run.out
            .starts_with("src/store.rs:15-17 function main (showing 14-17)\n\n")
    );
}

#[test]
fn a_file_without_an_extension_needs_a_language() {
    let project = Project::new(&[("bin/deploy", "#!/bin/sh\ndeploy() {\n  scp a b:\n}\n")]);
    let lang = ["--lang", "shell"];
    let outline = project.run(&[&["outline", "bin/deploy"], &lang[..]].concat());
    assert_eq!(outline.out, "bin/deploy (4 lines, shell)\n 2-4 deploy()\n");
    let slice = &["slice", "bin/deploy", "deploy"];
    let run = project.run(&[slice, &lang[..]].concat());
    let expected = "bin/deploy:2-4 function deploy\ndeploy() {\n  scp a b:\n}\n";
    assert_eq!((run.code, run.out.as_str()), (0, expected), "{}", run.err);
    let run = project.run(slice);
    assert_eq!(run.code, 2);
    assert!(run.err.contains("UNKNOWN_LANGUAGE"), "{}", run.err);
    // The extension knows better.
    let run = store().run(&["slice", "src/store.rs", "Store.len", "--lang", "shell"]);
    assert_eq!(run.code, 0);
}

#[test]
fn a_missing_symbol_comes_with_suggestions() {
    for (symbol, name, start, end) in [
        ("Store.oepn", "Store.open", 6, 8),
        ("store.LEN", "Store.len", 10, 12),
        ("mian", "main", 15, 17),
    ] {
        let run = store().run(&["slice", "src/store.rs", symbol, "--json"]);
        assert_eq!(run.code, 1);
        let similar = &run.json()["error"]["similar"][0];
        assert_eq!(similar["name"], name);
        assert_eq!(
            (&similar["start"], &similar["end"]),
            (&start.into(), &end.into())
        );
        let shown = format!("{name} ({start}-{end})");
        assert!(run.err.contains(&shown), "{}", run.err);
    }
    let run = store().run(&["slice", "src/store.rs", "unrelated", "--json"]);
    assert_eq!(run.json()["error"].get("similar"), None);
}

#[test]
fn refs_group_lines_by_file() {
    let project = store();
    project.write("src/z.rs", "// Store is great\nfn f() { Store::open(); }\n");
    let run = project.run(&["refs", "Store"]);
    let expected = "\
src/store.rs
 1 def pub struct Store {
 5 impl Store {
 16 [main] println!(\"{}\", Store::open().len());
src/z.rs
 1 com // Store is great
 2 [f] fn f() { Store::open(); }
5 found, 2 files searched
";
    assert_eq!((run.code, run.out.as_str()), (0, expected));
    let run = project.run(&["refs", "Store", "--max", "2"]);
    assert!(run.out.contains("… 3 left out"), "{}", run.out);
    assert_eq!(project.run(&["refs", "Store", "--lang", "python"]).code, 1);
}

#[test]
fn refs_take_paths_like_outline() {
    let project = store();
    project.write("lib/z.rs", "fn f() { Store::open(); }\n");
    let everything = project.run(&["refs", "Store"]);
    assert_eq!(everything.code, 0);
    for (args, found) in [
        (&["."][..], "4 found, 2 files searched\n"),
        (&["./"], "4 found, 2 files searched\n"),
        (&["src", "lib"], "4 found, 2 files searched\n"),
        (&["src/"], "3 found, 1 files searched\n"),
        (&["src/store.rs"], "3 found, 1 files searched\n"),
        (&["lib/z.rs", "--root", "."], "1 found, 1 files searched\n"),
    ] {
        let run = project.run(&[&["refs", "Store"], args].concat());
        assert_eq!((run.code, run.err.as_str()), (0, ""), "{args:?}");
        assert!(run.out.ends_with(found), "{args:?}: {}", run.out);
        assert!(found.starts_with('4') <= (run.out == everything.out));
    }
    let run = project.run(&["refs", "Store", "gone", "src", "--json"]);
    assert_eq!((run.code, &run.json()["total"]), (1, &3.into()));
    assert_eq!(run.json()["errors"][0]["code"], "NOT_FOUND");
    assert_eq!(run.err, "symcut: NOT_FOUND: gone does not exist\n");
}

#[test]
fn exit_codes_are_stable() {
    let project = store();
    project.write("notes.md", "");
    project.write("empty/notes.md", "");
    for (args, code) in [
        (&["outline", "src"][..], 0),
        (&["--help"], 0),
        (&["--version"], 0),
        (&["agent-guide"], 0),
        (&["config", "--show"], 0),
        (&["outline", "gone.rs"], 1),
        (&["outline", "empty"], 1),
        (&["slice", "src/store.rs", "gone"], 1),
        (&["refs", "gone"], 1),
        (&["outline", "src", "--root", "gone"], 1),
        (&[], 2),
        (&["outline"], 2),
        (&["outline", "src", "--depth", "0"], 2),
        (&["outline", "src", "--budget", "99"], 2),
        (&["outline", "src", "--lang", "cobol"], 2),
        (&["outline", "notes.md"], 2),
        (&["slice", "src", "Store"], 2),
        (&["refs", "two words"], 2),
        (&["refs", "Store", "gone.rs"], 1),
        (&["refs", "Store", "notes.md"], 2),
        (&["refs", "Store", ".env"], 3),
        (&["refs", "Store", "src", "../x.rs"], 3),
        (&["config"], 2),
        (&["--schema", "outline", "src"], 2),
        (&["outline", ".env"], 3),
        (&["slice", "secrets/config.yaml", "x"], 3),
        (&["outline", "../x.rs", "--root", "."], 3),
        (&["outline", "../x.rs"], 3),
        (&["slice", "/etc/hosts", "x", "--lang", "shell"], 3),
        (&["outline", "gone.rs", ".env", "src"], 3),
    ] {
        let run = project.run(args);
        assert_eq!(run.code, code, "{args:?}: {}{}", run.out, run.err);
        assert_eq!(
            run.err.is_empty(),
            code == 0 || args == ["refs", "gone"],
            "{args:?}"
        );
    }
}

#[test]
fn json_errors_go_to_standard_output_too() {
    let run = store().run(&["slice", ".env", "x", "--json"]);
    assert_eq!(run.code, 3);
    assert_eq!(run.json()["type"], "error");
    assert_eq!(run.json()["error"]["code"], "SECRET_DENIED");
    assert!(run.err.starts_with("symcut: SECRET_DENIED: "));
    let run = store().run(&["outline", "gone.rs", "src", "--json"]);
    assert_eq!(
        (run.code, run.json()["files"].as_array().unwrap().len()),
        (1, 1)
    );
    assert_eq!(run.json()["errors"][0]["code"], "NOT_FOUND");
}

/// A project that does not fit in any of the limits below.
fn large() -> Project {
    let project = Project::new(&[]);
    for file in 0..20 {
        let methods: Vec<_> = (0..file * 3)
            .map(|i| format!("    pub fn method_{i}(&self) -> u32 {{ {i} }}\n"))
            .collect();
        project.write(
            &format!("src/m{file:02}.rs"),
            &format!("impl M{file} {{\n{}}}\n", methods.concat()),
        );
    }
    project
}

#[test]
fn output_stays_within_the_budget() {
    let project = large();
    for budget in [100, 250, 500, 1_000, 5_000] {
        let tokens = budget.to_string();
        for form in [&[][..], &["--json"]] {
            let run = project.run(&[&["outline", "src", "--budget", &tokens], form].concat());
            assert_eq!(run.code, 0);
            assert!(
                run.out.len() <= budget * 4,
                "{} bytes for {budget}",
                run.out.len()
            );
        }
    }
    let lines = project
        .run(&["outline", "src", "--max-lines", "30"])
        .out
        .lines()
        .count();
    assert!((21..=31).contains(&lines), "{lines}");
}

#[test]
fn what_does_not_fit_is_counted() {
    let project = large();
    let all = project.run(&["outline", "src", "--json"]).json();
    let definitions = |json: &serde_json::Value| -> usize {
        let files = json["files"].as_array().unwrap().iter();
        files
            .map(|file| {
                let symbols = file["symbols"].as_array().unwrap().iter();
                let nested = symbols.map(|s| {
                    let children = s["children"].as_array().map_or(0, Vec::len);
                    1 + children + usize::try_from(s["folded"].as_u64().unwrap_or(0)).unwrap()
                });
                nested.sum::<usize>()
            })
            .sum()
    };
    for omitted in ["omitted", "omitted_files", "omitted_symbols"] {
        assert_eq!(all[omitted], 0);
    }
    let some = project
        .run(&["outline", "src", "--json", "--max-lines", "60"])
        .json();
    assert_eq!(definitions(&some), definitions(&all));
    // Small files are opened although large ones are not.
    let folded = |i: usize| some["files"][i]["symbols"][0].get("folded").is_some();
    assert!(!folded(1) && folded(19));
}

#[test]
fn omitted_files_and_definitions_are_told_apart() {
    let project = large();
    project.write("src/a.rs", &"fn a() {}\n".repeat(80));
    let some = project.run(&["outline", "src", "--json", "--max-lines", "30"]);
    let some = some.json();
    let few = project.run(&["outline", "src", "--json", "--max-lines", "8"]);
    let few = few.json();
    for (json, files, symbols) in [(some, 0, 91), (few, 13, 87)] {
        assert_eq!(json["omitted_files"], files);
        assert_eq!(json["omitted_symbols"], symbols);
        assert_eq!(json["omitted"], files + symbols);
    }
    let last = |lines| {
        let run = project.run(&["outline", "src", "--max-lines", lines]);
        run.out.lines().last().unwrap().to_owned()
    };
    let advice = "omitted (narrow to a subdir, add --depth 1, or raise --budget/--max-lines)";
    assert_eq!(last("8"), format!("… 13 files and 87 definitions {advice}"));
    assert_eq!(last("30"), format!("… 91 definitions {advice}"));
    assert_eq!(last("20"), format!("… 1 file and 99 definitions {advice}"));
}

#[test]
fn control_characters_do_not_reach_the_terminal() {
    let project = Project::new(&[("a.rs", "fn a() {\n    // \u{1b}[31mred\u{7}\n\t1;\n}\n")]);
    let run = project.run(&["slice", "a.rs", "a"]);
    assert!(run.out.contains("// [31mred\n\t1;"), "{:?}", run.out);
    let json = project.run(&["slice", "a.rs", "a", "--json"]).json();
    assert!(
        json["matches"][0]["code"]
            .as_str()
            .unwrap()
            .contains('\u{1b}')
    );
}

#[test]
fn marks_that_turn_text_around_do_not_reach_the_terminal() {
    let marks = "\u{061c}\u{200e}\u{200f}\u{202a}\u{202b}\u{202c}\u{202d}\u{202e}\
                 \u{2066}\u{2067}\u{2068}\u{2069}";
    let name = "safe_\u{202e}sr.txt.rs";
    let code = format!("fn load() {{\n\t// {marks}admin\n}}\n");
    let project = Project::new(&[("sub/a.rs", ""), (name, &code)]);
    for (args, code) in [
        (&["outline", "."][..], 0),
        (&["outline", name], 0),
        (&["slice", name, "load"], 0),
        (&["slice", name, "lo\u{202e}ad"], 1),
        (&["refs", "admin"], 0),
        (&["refs", "admin", name], 0),
        (&["outline", "gone\u{202e}.rs"], 1),
        (&["outline", "../\u{202e}evil.rs"], 3),
        (&["refs", "x", "\u{2066}.env"], 3),
    ] {
        for form in [&[][..], &["--json"]] {
            let run = project.run(&[args, form].concat());
            assert_eq!(run.code, code, "{args:?}: {}", run.err);
            for shown in [&run.out, &run.err] {
                assert!(
                    !shown.contains(|c| marks.contains(c)),
                    "{args:?}: {shown:?}"
                );
            }
        }
    }
    let run = project.run(&["slice", name, "load"]);
    assert!(run.out.contains("\n\t// admin\n}"), "{:?}", run.out);
    let listed = project.pipe(
        &["outline", "--files-from", "-"],
        "../\u{202e}evil.rs".as_bytes(),
    );
    assert_eq!(
        listed.err,
        "symcut: OUTSIDE_ROOT: ../ evil.rs is outside the root\n"
    );
    // A program still gets the code as it is.
    let json = project.run(&["slice", name, "load", "--json"]).json();
    assert!(json["matches"][0]["code"].as_str().unwrap().contains(marks));
}

#[test]
fn a_definition_on_a_giant_line_is_found_behind_its_uses() {
    let filler = "x();".repeat(70 * 1024 / 4);
    for uses in [1, 300] {
        let uses = "target(); ".repeat(uses);
        let text = format!("var a = 0; {uses}function target() {{ {filler} }}\n");
        let project = Project::new(&[("bundle.js", &text)]);
        let run = project.run(&["refs", "target"]);
        assert!(run.out.starts_with("bundle.js\n 1 def "), "{:.40}", run.out);
    }
}
