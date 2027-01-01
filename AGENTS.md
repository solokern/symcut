# Working in this repository

symcut outlines, slices and searches code for AI agents. `crates/symcut-core` is the library,
`crates/symcut-cli` the command. Read [ARCHITECTURE.md](ARCHITECTURE.md) before you change either.

## Check your work

```sh
cargo fmt --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
scripts/check-hygiene.sh
```

## Rules

- Never weaken the denylist, `--root` or the guarded read to make something work. New behavior there
  needs a test in `crates/symcut-core/tests/security.rs`, or `worktrees.rs` and `lists.rs` next to it.
- Files are opened in `reader.rs` and nowhere else.
- The library returns errors. It does not print, exit or panic.
- `.rs` files stay at or under 500 lines.
- JSON output only gains fields. After a change: `UPDATE_SCHEMA=1 cargo test -p symcut --test contract`.
- After a change to outlines: `UPDATE_GOLDEN=1 cargo test --workspace --test golden --test frameworks`,
  then read the difference. A golden file is evidence, not a formality.
- What an outline looks at is part of its output: wave sizes are fixed numbers, never the number of cores.
- Work must grow in step with the input. A new scan needs a hostile case in
  `crates/symcut-core/tests/adversarial.rs`.
- No personal names, addresses, home directories or private project names, also not in tests.
- `.github/workflows/release.yml` is generated. Change `dist-workspace.toml` and run `dist generate`.

## Find your way

```sh
cargo run -q -- outline crates/symcut-core/src --budget 1500
cargo run -q -- slice crates/symcut-core/src/workspace.rs Workspace.resolve
cargo run -q -- refs Target --root crates
```
