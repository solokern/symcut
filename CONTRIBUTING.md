# Contributing

Bug reports with a small file that shows the problem are the most useful contribution. For a new
feature, please open an issue first.

## Set up

Install [rustup](https://rustup.rs). It picks up the toolchain from `rust-toolchain.toml`. A C compiler
is needed for the grammars.

## Before a pull request

```sh
cargo fmt --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
scripts/check-hygiene.sh
```

CI runs the same on macOS and Linux, plus `cargo deny check`, the oldest supported Rust, and a static
Linux build.

## Tests that write files

| After changing | Run | Then |
|---|---|---|
| What an outline contains | `UPDATE_GOLDEN=1 cargo test --workspace --test golden --test frameworks` | Read the difference |
| JSON output | `UPDATE_SCHEMA=1 cargo test -p symcut --test contract` | Check that fields were only added |
| Speed or size of output | `benches/run.sh --update` | Commit the table in `README.md` |

Commands in `console` blocks of the README are run by a test and must match, as must the agent guide
and the list of denied names in `SECURITY.md`.

## Style

- A comment says why. The code says what.
- Files stay under 500 lines.
- No `unwrap`, `expect`, `panic!` or unchecked indexing outside tests. Lints enforce this.
- A fix comes with a test that fails without it.
- Changes to paths, reading or policy need a test in `crates/symcut-core/tests/security.rs`.

Commit messages follow [Conventional Commits](https://www.conventionalcommits.org), such as
`fix(swift): keep generic constraints in signatures`.

## Releasing

1. Update the version in `Cargo.toml` and add a section to `CHANGELOG.md`. `git cliff --unreleased`
   drafts one.
2. Tag the commit on `main`, for example `v0.2.0`, and push the tag.
3. `release.yml` builds the archives, attests them, and publishes the GitHub release and the Homebrew
   formula. It needs a `HOMEBREW_TAP_TOKEN` secret that can write to `solokern/homebrew-tap`.
4. Run `cargo publish -p symcut-core`, then `cargo publish -p symcut`.

`release.yml` is written by [dist](https://axodotdev.github.io/cargo-dist/). Change
`dist-workspace.toml` and run `dist generate` instead of editing it.

## License

Contributions are licensed under MIT and Apache-2.0, like the project.
