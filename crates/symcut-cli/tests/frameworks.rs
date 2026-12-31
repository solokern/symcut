//! What an agent sees of code whose meaning is in its attributes, decorators and fields:
//! `FastAPI`, `SwiftUI`, `NestJS`, Rust and Go. The sources are in `frameworks/`.

#![allow(
    clippy::disallowed_methods,
    clippy::unwrap_used,
    reason = "a test should stop at the first surprise, and reads its own directory"
)]

mod common;

use common::{Project, Run};
use std::{fs, path::Path};

/// In place of every value, so that one search tells whether an outline shows values.
const SECRET: &str = "hunter2";

fn run(args: &[&str]) -> Run {
    let sources = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/frameworks");
    Project::new(&[]).run_in(sources.to_str().unwrap(), args)
}

/// `UPDATE_GOLDEN=1 cargo test -p symcut --test frameworks` writes what is expected.
#[test]
fn outlines_show_attributes_and_fields_but_no_values() {
    let shown = run(&["outline", "."]).out;
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/frameworks/outline.txt");
    if std::env::var_os("UPDATE_GOLDEN").is_some() {
        fs::write(&path, &shown).unwrap();
    }
    assert_eq!(shown, fs::read_to_string(&path).unwrap());
    let json = run(&["outline", ".", "--json"]);
    for outline in [&shown, &json.out] {
        assert!(!outline.contains(SECRET), "{outline}");
    }
}

#[test]
fn json_lists_attributes_apart_from_the_signature() {
    let json = run(&["outline", "api.py", "users.controller.ts", "--json"]).json();
    let symbols = json["files"].as_array().unwrap().iter();
    let mut symbols = symbols.flat_map(|file| file["symbols"].as_array().unwrap());
    let read = symbols.find(|s| s["name"] == "read_item").unwrap();
    assert_eq!(
        read["attrs"],
        serde_json::json!([
            "@router.get(\"/items/{item_id}\", response_model=Item, …)",
            "@limiter.limit(\"5/minute\")"
        ])
    );
    let signature = read["signature"].as_str().unwrap();
    assert!(signature.starts_with("async def read_item("), "{signature}");
    let health = symbols.find(|s| s["name"] == "health").unwrap();
    assert_eq!(
        health["attrs"],
        serde_json::json!(["@app.route(\"/health\")"])
    );
    let user = symbols.find(|s| s["name"] == "User").unwrap();
    assert_eq!(user.get("attrs"), None, "nothing to say");
    assert_eq!(user["children"][0]["kind"], "field");
}

#[test]
fn slices_start_with_comments_and_attributes() {
    for (file, symbol, header, first, last) in [
        (
            "api.py",
            "read_item",
            "33-36 function read_item",
            "@router.get(\"/items/{item_id}\", response_model=Item, dependencies=[",
            "    return await store.read(item_id)",
        ),
        (
            "CartView.swift",
            "CartModel.add",
            "15-20 method CartModel.add (showing 12-20)",
            "    /// Adds one item.\n    ///\n    /// Twice is fine.\n    @discardableResult\n",
            "        return items.count\n    }",
        ),
        (
            "CartView.swift",
            "CartModel",
            "4-21 class CartModel (showing 3-21)",
            "/// The state behind the cart.\n@MainActor\n@Observable\nfinal class CartModel {\n",
            "    }\n}",
        ),
        (
            "users.controller.ts",
            "UsersController.findOne",
            "25-29 method UsersController.findOne (showing 22-29)",
            "  /**\n   * One user.\n   */\n  @Get(':id')\n  @UseGuards(AuthGuard)\n  async findOne(",
            "    return this.users.findOne(id);\n  }",
        ),
        (
            "users.controller.ts",
            "UsersController",
            "14-36 class UsersController (showing 11-36)",
            "/**\n * Users over HTTP.\n */\n@Controller('users')\n@UseGuards(AuthGuard)\nexport class",
            "  }\n}",
        ),
        (
            "store.rs",
            "Store.open",
            "28-33 method Store.open (showing 27-33)",
            "    /// Opens it.\n    #[inline]\n    #[must_use]\n    #[cfg(feature = \"std\")]\n    pub fn",
            "    }",
        ),
        (
            "store.rs",
            "Event",
            "16-22 enum Event (showing 15-22)",
            "/** What can happen. */\n#[derive(Debug)]\npub enum Event {\n",
            "}",
        ),
        (
            "store.rs",
            "opens",
            "38-42 function tests.opens",
            "    #[test]\n",
            "    }",
        ),
        (
            "store.go",
            "Open",
            "23-25 function Open (showing 20-25)",
            "// Open opens a store.\n//\n// It never fails.\nfunc Open(",
            "}",
        ),
        (
            "store.go",
            "Store.Get",
            "29-32 method Store.Get",
            // The comment above it has a blank line in between.
            "func (s *Store) Get(",
            "}",
        ),
    ] {
        let run = run(&["slice", file, symbol]);
        let (heading, code) = run.out.split_once('\n').unwrap();
        assert_eq!(heading, format!("{file}:{header}"));
        assert!(code.starts_with(first), "{symbol}: {code}");
        assert!(code.trim_end().ends_with(last), "{symbol}: {code}");
    }
}

#[test]
fn fields_fold_before_methods_do() {
    let methods = |out: &str| out.contains("findOne(") && out.contains("read_item(");
    let all = run(&["outline", "."]).out;
    let some = run(&["outline", ".", "--max-lines", "52"]).out;
    assert!(methods(&all) && methods(&some), "{some}");
    assert!(all.contains("  4 readonly id: string"), "{all}");
    assert!(some.contains("export interface User (+3)"), "{some}");
    let top = run(&["outline", "store.rs", "--depth", "1"]).out;
    assert!(top.contains("pub struct Store<T> (+2)\n"), "{top}");
    assert!(top.contains("pub enum Event (+4)\n"), "{top}");
}
