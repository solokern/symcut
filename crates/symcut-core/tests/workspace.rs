//! Outlines, slices and references over real directories.

#![allow(
    clippy::unwrap_used,
    reason = "a test should stop at the first surprise"
)]

use std::{fs, path::Path};
use symcut_core::{Error, Language, Policy, RefKind, Workspace};
use tempfile::TempDir;

fn project(files: &[(&str, &str)]) -> (TempDir, Workspace) {
    let dir = tempfile::tempdir().unwrap();
    for (file, text) in files {
        let path = dir.path().join(file);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }
    let workspace = Workspace::open(Some(dir.path()), Policy::default()).unwrap();
    (dir, workspace)
}

fn fixtures() -> Workspace {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
    Workspace::open(Some(&dir), Policy::default()).unwrap()
}

fn paths(workspace: &Workspace, path: &str) -> Vec<String> {
    workspace
        .outline(&[path], &[])
        .files
        .into_iter()
        .map(|f| f.path)
        .collect()
}

#[test]
fn walks_follow_gitignore_and_skip_noise() {
    let (_dir, workspace) = project(&[
        (".gitignore", "*.gen.rs\n/local/\n"),
        ("src/a.rs", ""),
        ("src/b.gen.rs", ""),
        ("src/keep/.gitignore", "!c.gen.rs\n"),
        ("src/keep/c.gen.rs", ""),
        ("local/d.rs", ""),
        ("src/local/e.rs", ""),
        ("node_modules/x/index.js", ""),
        ("target/f.rs", ""),
        (".hidden/g.rs", ""),
        ("notes.md", ""),
    ]);
    assert_eq!(
        paths(&workspace, "."),
        ["src/a.rs", "src/keep/c.gen.rs", "src/local/e.rs"]
    );
    // The `.gitignore` above a subdirectory still counts.
    assert_eq!(
        paths(&workspace, "src"),
        ["src/a.rs", "src/keep/c.gen.rs", "src/local/e.rs"]
    );
    // What is named directly is read.
    assert_eq!(
        paths(&workspace, "node_modules/x"),
        ["node_modules/x/index.js"]
    );
    assert_eq!(paths(&workspace, "src/b.gen.rs"), ["src/b.gen.rs"]);
}

#[test]
fn a_walk_stops_at_the_file_limit() {
    let (_dir, workspace) = project(&[("a.rs", ""), ("b/c.rs", ""), ("d.rs", "")]);
    let workspace = workspace.with_policy(Policy::default().max_files(2));
    let report = workspace.outline(&["."], &[]);
    let found: Vec<_> = report.files.iter().map(|f| f.path.as_str()).collect();
    assert_eq!(found, ["a.rs", "b/c.rs"], "the first ones in path order");
    assert!(report.skipped.file_limit_reached);
}

#[test]
fn one_bad_path_does_not_hide_the_others() {
    let (_dir, workspace) = project(&[("a.rs", "fn a() {}"), ("notes.md", "")]);
    let report = workspace.outline(&["a.rs", "gone.rs", "notes.md", "a.rs", "."], &[]);
    assert_eq!(report.files.len(), 1, "a file is outlined once");
    let codes: Vec<_> = report.errors.iter().map(Error::code).collect();
    assert_eq!(codes, ["NOT_FOUND", "UNKNOWN_LANGUAGE"]);
}

#[test]
fn a_language_filters_walks_and_explains_unknown_files() {
    let (_dir, workspace) = project(&[
        ("a.rs", ""),
        ("b.ts", ""),
        ("c.tsx", ""),
        ("run", "deploy() {\n}\n"),
    ]);
    let count = |languages: &[Language]| workspace.outline(&["."], languages).files.len();
    assert_eq!(
        (
            count(&[]),
            count(&[Language::TypeScript]),
            count(&[Language::Tsx])
        ),
        (3, 2, 1)
    );
    let report = workspace.outline(&["run"], &[Language::Shell]);
    assert_eq!(report.files[0].outline.symbols[0].name, "deploy");
}

#[test]
fn slices_are_exact_and_qualified() {
    let workspace = fixtures();
    let source = include_str!("fixtures/cache.rs");
    let report = workspace
        .slice("cache.rs", "LruCache::insert", None, 0)
        .unwrap();
    let [found] = report.matches.as_slice() else {
        panic!("{report:?}")
    };
    assert!(source.contains(&found.code));
    assert!(found.code.starts_with("    pub fn insert(") && found.code.ends_with("\n    }"));
    let wider = workspace
        .slice("cache.rs", "LruCache.insert", None, 2)
        .unwrap();
    assert_eq!(wider.matches[0].shown.start, found.shown.start - 2);
    assert_eq!(wider.matches[0].shown.end, found.shown.end + 2);
}

#[test]
fn slices_put_the_definition_before_its_extensions() {
    let workspace = fixtures();
    let report = workspace.slice("cache.rs", "LruCache", None, 0).unwrap();
    assert_eq!(report.matches.len(), 1);
    assert!(
        report.matches[0]
            .signature
            .starts_with("pub struct LruCache")
    );
    assert_eq!(report.related.len(), 2, "two impl blocks");
    let overloads = workspace.slice("api-client.ts", "parse", None, 0).unwrap();
    assert_eq!(overloads.matches.len(), 3);
}

#[test]
fn slices_find_details_receivers_and_aliases() {
    let workspace = fixtures();
    for (file, symbol, start) in [
        ("cache.rs", "Entry.value", 38),
        ("scheduler.go", "Scheduler.Stop", 130),
        ("scheduler.go", "Cache.Get", 167),
        ("InventoryStore.swift", "timedOut", 25),
        ("matrix.cpp", "Matrix::operator*", 38),
        ("ring_buffer.h", "ring_buffer", 14),
        ("release.sh", "write-manifest", 31),
        ("RateLimiter.java", "Bucket.take", 45),
        ("TaskRepository.kt", "TaskRepository.complete", 58),
    ] {
        let report = workspace.slice(file, symbol, None, 0).unwrap();
        assert_eq!(report.matches[0].symbol.span.start, start, "{symbol}");
    }
}

#[test]
fn a_missing_symbol_suggests_similar_ones() {
    let suggestions = |symbol: &str| {
        let missing = fixtures().slice("InventoryStore.swift", symbol, None, 0);
        let Err(Error::SymbolNotFound { similar, .. }) = missing else {
            panic!("{symbol}: {missing:?}")
        };
        let shown = similar.iter().map(|s| format!("{} ({})", s.name, s.span));
        shown.collect::<Vec<_>>()
    };
    let reserve = "InventoryStore.reserve (82-103)";
    assert_eq!(suggestions("resreve")[0], reserve);
    assert_eq!(suggestions("Reserve")[0], reserve);
    assert_eq!(
        suggestions("InventoryStore.relese")[0],
        "InventoryStore.release (105-110)"
    );
    assert_eq!(suggestions("somethingElse"), [""; 0]);
    let missing = fixtures().slice("InventoryStore.swift", "resreve", None, 0);
    assert!(missing.unwrap_err().to_string().contains(reserve));
    let empty = fixtures().slice("cache.rs", "::", None, 0).unwrap_err();
    assert_eq!(empty.code(), "INVALID_SYMBOL");
}

#[test]
fn refs_tell_definitions_uses_and_mentions_apart() {
    let (_dir, workspace) = project(&[
        (
            "b_use.ts",
            "import { load } from './a';\n\nclass App {\n  start() {\n    return load(1);\n  }\n}\n",
        ),
        ("a_text.ts", "// load is elsewhere\nconst label = 'load';\n"),
        (
            "c_def.ts",
            "export function load(id: number) {\n  return reload(id);\n}\n",
        ),
        ("notes.md", "load\n"),
    ]);
    let report = workspace.refs("load", &[]).unwrap();
    let found: Vec<_> = report
        .files
        .iter()
        .flat_map(|f| {
            f.refs
                .iter()
                .map(|r| (f.path.as_str(), r.line, r.kind, r.within.as_str()))
        })
        .collect();
    assert_eq!(
        found,
        [
            ("c_def.ts", 1, RefKind::Definition, ""),
            ("b_use.ts", 1, RefKind::Reference, ""),
            ("b_use.ts", 5, RefKind::Reference, "App.start"),
            ("a_text.ts", 1, RefKind::Comment, ""),
            ("a_text.ts", 2, RefKind::String, "label"),
        ]
    );
    assert_eq!((report.total(), report.scanned), (5, 3));
    assert_eq!(
        workspace.refs("two words", &[]).unwrap_err().code(),
        "INVALID_SYMBOL"
    );
}

#[test]
fn refs_can_be_narrowed_to_paths() {
    let (_dir, workspace) = project(&[
        ("src/a.rs", "fn load() {}\n"),
        ("src/b.rs", "fn b() { load() }\n"),
        ("lib/c.rs", "fn c() { load() }\n"),
        ("lib/other.rs", "fn other() {}\n"),
        ("run", "load\n"),
        ("large.rs", "fn too_large_to_read() { load() }\n"),
    ]);
    let workspace = workspace.with_policy(Policy::default().max_file_bytes(20));
    let search = |paths: &[&str], languages: &[Language]| {
        let report = workspace.refs_in("load", paths, languages).unwrap();
        let files: Vec<_> = report.files.into_iter().map(|f| f.path).collect();
        let errors: Vec<_> = report.errors.iter().map(Error::code).collect();
        (files.join(" "), report.scanned, errors)
    };
    let everything = search(&["."], &[]);
    assert_eq!(everything, ("src/a.rs lib/c.rs src/b.rs".into(), 4, vec![]));
    assert_eq!(search(&["src"], &[]).0, "src/a.rs src/b.rs");
    assert_eq!(search(&["lib/c.rs"], &[]), ("lib/c.rs".into(), 1, vec![]));
    // A file counts once, however often it is covered.
    assert_eq!(search(&["src/b.rs", ".", "src"], &[]).1, 4);
    // A bad path is reported, and does not hide the others.
    assert_eq!(
        search(&["gone", "src/b.rs", "run", "large.rs"], &[]),
        (
            "src/b.rs".into(),
            1,
            vec!["NOT_FOUND", "UNKNOWN_LANGUAGE", "TOO_LARGE"]
        )
    );
    assert_eq!(search(&["run"], &[Language::Shell]).0, "run");
}
