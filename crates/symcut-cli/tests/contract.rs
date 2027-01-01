//! Promises made in the schema and the documentation.

#![allow(
    clippy::disallowed_methods,
    clippy::unwrap_used,
    reason = "a test should stop at the first surprise, and reads its own repository"
)]

mod common;

use common::{Project, repository};
use std::fs;

fn read(file: &str) -> String {
    fs::read_to_string(repository().join(file)).unwrap()
}

#[test]
fn the_printed_schema_is_the_checked_in_one() {
    let printed = Project::new(&[]).run(&["--schema"]);
    assert_eq!(printed.code, 0);
    let path = repository().join("schemas/v1.output.schema.json");
    if std::env::var_os("UPDATE_SCHEMA").is_some() {
        fs::write(&path, &printed.out).unwrap();
    }
    assert_eq!(
        printed.out,
        fs::read_to_string(&path).unwrap(),
        "run `UPDATE_SCHEMA=1 cargo test --test contract` and review the difference"
    );
}

#[test]
fn every_document_matches_the_schema() {
    let schema = serde_json::from_str(&read("schemas/v1.output.schema.json")).unwrap();
    let validator = jsonschema::validator_for(&schema).unwrap();
    let project = Project::new(&[
        (
            "a.rs",
            "#[derive(Debug)]\nstruct A;\nimpl A { fn b(&self) {} }\nfn broken( {",
        ),
        (".env", ""),
        ("b.py", "from a import A\n"),
        ("changed.txt", "a.rs\ndeleted.rs\n.env\n"),
    ]);
    for file in 0..70 {
        project.write(&format!("many/f{file}.rs"), "fn f() {}\n");
    }
    for args in [
        &["outline", "."][..],
        &["outline", ".", "--depth", "1"],
        &["outline", ".", "--max-lines", "2"],
        &["outline", "many", "--budget", "100"],
        &["outline", ".env", "a.rs"],
        &["outline", "--files-from", "changed.txt"],
        &["refs", "A", "--files-from", "changed.txt"],
        &["slice", "a.rs", "A", "--context", "1"],
        &["slice", "a.rs", "gone"],
        &["slice", "a.rs", "AA"],
        &["refs", "A", "--max", "1"],
        &["refs", "A", "a.rs", ".env"],
        &["config", "--show", "--preset", "strict"],
    ] {
        let json = project.run(&[args, &["--json"]].concat()).json();
        let errors: Vec<String> = validator
            .iter_errors(&json)
            .map(|e| e.to_string())
            .collect();
        assert_eq!(errors, [""; 0], "{args:?}: {json}");
        assert_eq!(json["schema_version"], 1);
        // The fields that are there only when they have something to say.
        let is_short = args.contains(&"many") || args.contains(&"--max-lines");
        assert_eq!(json.get("stopped_early").is_some(), is_short, "{args:?}");
        let is_missing = json["skipped"].get("missing").is_some();
        assert_eq!(is_missing, args.contains(&"changed.txt"), "{args:?}");
    }
    let unknown = serde_json::json!({ "type": "outline", "schema_version": 2 });
    assert!(!validator.is_valid(&unknown));
}

#[test]
fn the_documentation_lists_the_whole_security_floor() {
    let config = Project::new(&[])
        .run(&["config", "--show", "--json"])
        .json();
    let security = read("SECURITY.md");
    for tier in ["always_denied", "except_below", "denied_unless_source"] {
        for rule in config["security_floor"][tier].as_array().unwrap() {
            let rule = rule.as_str().unwrap();
            assert!(
                security.contains(&format!("`{rule}`")),
                "SECURITY.md lacks {rule}"
            );
        }
    }
}

#[test]
fn the_readme_carries_the_agent_guide() {
    let guide = Project::new(&[]).run(&["agent-guide"]).out;
    assert!(
        read("README.md").contains(&guide),
        "copy `symcut agent-guide` into README.md"
    );
}

#[test]
fn the_examples_in_the_readme_are_real() {
    let fixtures = repository().join("crates/symcut-core/tests/fixtures");
    let project = Project::new(&[]);
    let readme = read("README.md");
    let mut examples = 0;
    for block in readme.split("```console\n").skip(1) {
        let (block, _) = block.split_once("```").unwrap();
        for example in block.split("$ symcut ").skip(1) {
            let (command, shown) = example.split_once('\n').unwrap();
            let args: Vec<&str> = command.split(' ').collect();
            let printed = project.run_in(fixtures.to_str().unwrap(), &args).out;
            assert_eq!(shown.trim_end(), printed.trim_end(), "symcut {command}");
            examples += 1;
        }
    }
    assert!(examples > 0);
}
