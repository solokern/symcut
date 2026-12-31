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
        (&["config"], 2),
        (&["--schema", "outline", "src"], 2),
        (&["outline", ".env"], 3),
        (&["slice", "secrets/config.yaml", "x"], 3),
        (&["outline", "../x.rs", "--root", "."], 3),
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
    assert_eq!(all["omitted"], 0);
    let some = project
        .run(&["outline", "src", "--json", "--max-lines", "60"])
        .json();
    assert_eq!(definitions(&some), definitions(&all));
    // Small files are opened although large ones are not.
    let folded = |i: usize| some["files"][i]["symbols"][0].get("folded").is_some();
    assert!(!folded(1) && folded(19));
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
