//! Compares the symbols of every fixture with a reviewed listing next to it.
//!
//! `UPDATE_GOLDEN=1 cargo test -p symcut-core --test golden` rewrites the listings.

#![allow(
    clippy::disallowed_methods,
    clippy::expect_used,
    clippy::unwrap_used,
    reason = "a test should stop at the first surprise"
)]

use std::{fmt::Write, fs, path::Path};
use symcut_core::{Language, Symbol, outline_source};

/// One line per symbol. `~` marks details that outlines leave out, `=` marks stored state, and
/// `doc` is the line where the documentation starts.
fn listing(symbols: &[Symbol], level: usize, out: &mut String) {
    for s in symbols {
        let mark = match (s.detail, s.stored) {
            (true, _) => "~",
            (_, true) => "=",
            _ => "",
        };
        let docs = s
            .doc_line
            .map(|line| format!(" doc {line}"))
            .unwrap_or_default();
        let attrs: String = s.attrs.iter().flat_map(|a| [a, " "]).collect();
        let folded = if s.folded { " folded" } else { "" };
        let receiver = s
            .receiver
            .as_ref()
            .map(|r| format!("{r}."))
            .unwrap_or_default();
        let aliases = if s.aliases.is_empty() {
            String::new()
        } else {
            format!(" ({})", s.aliases.join(", "))
        };
        let indent = "  ".repeat(level);
        let name = format!("{mark}{} {receiver}{}{aliases}{folded}", s.kind, s.name);
        writeln!(
            out,
            "{indent}{} {name} @{}{docs} | {attrs}{}",
            s.span, s.name_line, s.signature
        )
        .unwrap();
        listing(&s.children, level + 1, out);
    }
}

#[test]
fn fixtures_match_their_listings() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
    let update = std::env::var_os("UPDATE_GOLDEN").is_some();
    let mut seen = Vec::new();
    let mut wrong = Vec::new();
    for entry in fs::read_dir(&dir).unwrap() {
        let path = entry.unwrap().path();
        let Some(language) = Language::from_path(&path) else {
            continue;
        };
        seen.push(language);
        let outline = outline_source(language, &fs::read_to_string(&path).unwrap());
        let mut listed = format!(
            "{language}, {} lines, partial: {}\n",
            outline.lines, outline.partial
        );
        listing(&outline.symbols, 0, &mut listed);
        let golden = path.with_file_name(format!("{}.golden", path.file_name().unwrap().display()));
        if update {
            fs::write(&golden, &listed).unwrap();
        } else if fs::read_to_string(&golden).unwrap_or_default() != listed {
            wrong.push(format!("{}:\n{listed}", golden.display()));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    for language in Language::ALL {
        assert!(seen.contains(language), "no fixture for {language}");
    }
}
