# symcut-core

Tree-sitter outlines, symbol slices and reference search for source code, with a built-in secret
denylist. This is the library behind the [`symcut`](https://github.com/solokern/symcut) command.

```rust,no_run
use symcut_core::{Policy, Workspace};

fn main() -> symcut_core::Result<()> {
    let workspace = Workspace::open(Some("path/to/repo".as_ref()), Policy::default())?;
    let report = workspace.slice("src/store.rs", "Store.open", None, 0)?;
    for found in &report.matches {
        println!("{}", found.code);
    }
    Ok(())
}
```

The library never prints, never exits the process and contains no `unsafe` code. macOS and Linux.

Licensed under either of Apache-2.0 or MIT at your option.
