//! Layered settings: who may change what.

#![allow(
    clippy::indexing_slicing,
    clippy::unwrap_used,
    reason = "a test should stop at the first surprise"
)]

mod common;

use common::Project;
use serde_json::Value;

fn setting(project: &Project, args: &[&str], name: &str) -> (Value, String) {
    let run = project.run(&[&["config", "--show", "--json"], args].concat());
    assert_eq!(run.code, 0, "{}", run.err);
    let setting = run.json()["limits"][name].take();
    (
        setting["value"].clone(),
        setting["origin"].as_str().unwrap().to_owned(),
    )
}

#[test]
fn later_layers_win() {
    let project = Project::new(&[("a.rs", "")]);
    let max_lines = |args: &[&str]| setting(&project, args, "max_lines");
    assert_eq!(max_lines(&[]), (400.into(), "default".into()));
    project.user_config("preset = \"strict\"\n[limits]\nmax_lines = 900\n");
    assert_eq!(max_lines(&[]), (900.into(), "user".into()));
    assert_eq!(
        setting(&project, &[], "max_refs"),
        (25.into(), "user".into())
    );
    project.write(".symcut.toml", "[limits]\nmax_lines = 300\n");
    assert_eq!(max_lines(&[]), (300.into(), "repo".into()));
    assert_eq!(
        max_lines(&["--preset", "strict"]),
        (150.into(), "cli".into())
    );
    assert_eq!(
        setting(&project, &[], "depth"),
        (Value::Null, "default".into())
    );
}

#[test]
fn a_repository_can_only_tighten() {
    let project = Project::new(&[("a.rs", "")]);
    project.write(
        ".symcut.toml",
        "preset = \"default\"\n[limits]\nmax_lines = 9999\nmax_file_bytes = 99999999\nmax_refs = 5\n",
    );
    assert_eq!(
        setting(&project, &[], "max_lines"),
        (400.into(), "default".into())
    );
    assert_eq!(
        setting(&project, &[], "max_file_bytes"),
        (2_097_152.into(), "default".into())
    );
    assert_eq!(
        setting(&project, &[], "max_refs"),
        (5.into(), "repo".into())
    );
}

#[test]
fn a_file_overrides_its_own_preset() {
    let project = Project::new(&[("a.rs", "")]);
    let max_lines = || setting(&project, &[], "max_lines");
    project.write(
        ".symcut.toml",
        "preset = \"strict\"\n[limits]\nmax_lines = 250\n",
    );
    assert_eq!(max_lines(), (250.into(), "repo".into()));
    // What the file does not mention comes from the preset.
    assert_eq!(
        setting(&project, &[], "max_refs"),
        (25.into(), "repo".into())
    );
    // The result still has to be tighter than what the user chose.
    project.user_config("[limits]\nmax_lines = 200\n");
    assert_eq!(max_lines(), (200.into(), "user".into()));
}

#[test]
fn nobody_can_raise_the_size_ceiling_or_open_the_floor() {
    let project = Project::new(&[(".env", "KEY=1"), ("secrets/config.yaml", "a: 1")]);
    project.user_config("[limits]\nmax_file_bytes = 99999999999\n");
    assert_eq!(setting(&project, &[], "max_file_bytes").0, 16_777_216);
    for attempt in ["!.env", "!*.env", "!secrets/"] {
        for list in ["ignore", "deny"] {
            let config = format!("[paths]\n{list} = [\"{attempt}\"]\n");
            project.user_config("");
            project.write(".symcut.toml", &config);
            let run = project.run(&["outline", "."]);
            assert_eq!(run.code, 3, "{config}");
            assert!(run.err.contains("INVALID_CONFIG"), "{}", run.err);
            project.write(".symcut.toml", "");
            project.user_config(&config);
            assert_eq!(project.run(&["outline", "."]).code, 3, "{config}");
        }
    }
    project.user_config("");
    for path in [".env", "secrets/config.yaml", "./secrets/config.yaml"] {
        for extra in [
            &[][..],
            &["--root", "."],
            &["--preset", "default"],
            &["--lang", "shell"],
        ] {
            let run = project.run(&[&["outline", path], extra].concat());
            assert_eq!(run.code, 3, "{path} {extra:?}");
            assert!(run.err.contains("SECRET_DENIED"), "{}", run.err);
        }
    }
}

#[test]
fn mistakes_in_a_config_are_reported() {
    let project = Project::new(&[("a.rs", "")]);
    for (config, hint) in [
        ("deny = [\"x\"]", "unknown field"),
        ("[paths]\ndenny = [\"x\"]", "unknown field"),
        ("[limits]\nmax_lines = 0", "nonzero"),
        ("[limits]\nbudget = 5", "at least 100"),
        ("preset = \"lenient\"", "unknown variant"),
        ("[paths]\ndeny = [\"[z-a]\"]", "bad pattern"),
        ("not toml", "symcut.toml"),
    ] {
        project.write(".symcut.toml", config);
        let run = project.run(&["outline", "a.rs"]);
        assert_eq!(run.code, 3, "{config}");
        assert!(run.err.contains(hint), "{config}: {}", run.err);
    }
}

#[test]
fn repository_rules_hold_in_every_directory_and_narrower_root() {
    let project = Project::new(&[
        ("repo/.git/HEAD", ""),
        ("repo/.symcut.toml", "[paths]\ndeny = [\"/src/keys/\"]\n"),
        ("repo/src/.symcut.toml", "[paths]\nignore = [\"/b.rs\"]\n"),
        ("repo/src/keys/a.rs", "fn a() {}"),
        ("repo/src/b.rs", "fn b() {}"),
        ("repo/src/c.rs", "fn c() {}"),
    ]);
    assert_eq!(
        project.run_in("repo", &["outline", "src/keys/a.rs"]).code,
        3
    );
    assert_eq!(
        project.run_in("repo/src", &["outline", "keys/a.rs"]).code,
        3
    );
    assert_eq!(
        project.run_in("repo/src/keys", &["outline", "a.rs"]).code,
        3
    );
    assert_eq!(
        project
            .run(&["outline", "keys/a.rs", "--root", "repo/src"])
            .code,
        3
    );
    let run = project.run_in("repo/src", &["outline", "."]);
    assert!(run.out.starts_with("c.rs (1 lines, rust)"), "{}", run.out);
    assert!(run.out.ends_with("skipped 1 denied\n"), "{}", run.out);
}

#[test]
fn a_config_below_the_start_counts_for_its_directory() {
    let rules = "preset = \"strict\"\n[paths]\nignore = [\"gen.rs\"]\ndeny = [\"private.rs\"]\n";
    let project = Project::new(&[
        ("private.rs", "fn top() {}"),
        ("sub/.symcut.toml", rules),
        ("sub/private.rs", "fn hidden() {}"),
        ("sub/gen.rs", "fn generated() {}"),
        ("sub/dump.db/x.rs", "fn dumped() {}"),
        ("sub/open.rs", "fn open() {}"),
    ]);
    let inside = project.run_in("sub", &["outline", "."]);
    assert_eq!(
        inside.out,
        "open.rs (1 lines, rust)\n 1 fn open()\nskipped 2 denied\n"
    );
    let outside = project.run(&["outline", "sub", "--root", "."]);
    assert_eq!(outside.out, inside.out.replace("open.rs", "sub/open.rs"));
    let everything = project.run(&["outline", ".", "--root", "."]).out;
    assert!(everything.contains("fn top()") && !everything.contains("hidden"));
    for args in [
        &["outline", "sub/private.rs", "--root", "."][..],
        &["slice", "sub/private.rs", "hidden"],
        &["slice", "sub/dump.db/x.rs", "dumped"],
    ] {
        let run = project.run(args);
        assert_eq!(run.code, 3, "{args:?}: {}", run.out);
        assert!(run.err.contains("POLICY_DENIED"), "{}", run.err);
    }
    assert_eq!(project.run(&["refs", "hidden"]).code, 1);
    // A mistake in a deny list is not passed over.
    project.write("sub/.symcut.toml", "deny = [\"private.rs\"]\n");
    for args in [
        &["outline", "."][..],
        &["refs", "hidden"],
        &["slice", "sub/open.rs", "open"],
    ] {
        let run = project.run(args);
        assert_eq!(run.code, 3, "{args:?}: {}", run.out);
        assert!(run.err.contains("INVALID_CONFIG: "), "{}", run.err);
        assert!(run.err.contains("sub/.symcut.toml"), "{}", run.err);
    }
}

#[test]
fn a_linked_repository_config_is_refused_and_a_linked_user_config_is_not() {
    let project = Project::new(&[("a.rs", ""), ("real.toml", "[limits]\nmax_refs = 7\n")]);
    std::fs::create_dir(project.path(".xdg/symcut")).unwrap();
    std::os::unix::fs::symlink(
        project.path("real.toml"),
        project.path(".xdg/symcut/config.toml"),
    )
    .unwrap();
    assert_eq!(
        setting(&project, &[], "max_refs"),
        (7.into(), "user".into())
    );
    std::os::unix::fs::symlink(project.path("real.toml"), project.path(".symcut.toml")).unwrap();
    let run = project.run(&["outline", "a.rs"]);
    assert_eq!(run.code, 3);
    assert!(run.err.contains("not a regular file"), "{}", run.err);
}

#[test]
fn presets_skip_what_they_say() {
    let project = Project::new(&[("app.min.js", ""), ("a_pb2.py", ""), ("a.py", "")]);
    let files = |preset| {
        let run = project.run(&["outline", ".", "--json", "--preset", preset]);
        run.json()["files"].as_array().map_or(0, Vec::len)
    };
    assert_eq!((files("default"), files("web"), files("python")), (3, 2, 2));
}
