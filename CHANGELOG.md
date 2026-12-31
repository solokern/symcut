# Changelog

All notable changes to this project are listed here. Versions follow
[Semantic Versioning](https://semver.org).

## 0.1.0 - 2026-12-31

First release.

- `outline`, `slice` and `refs` for Swift, TypeScript, TSX, JavaScript, Rust, Python and Go with
  tree-sitter, and for C, C++, Java, Kotlin, Blood and shell with a line scanner
- Outlines show attributes, decorators, fields and enum cases, but no values. `slice` includes the
  comment above a definition
- `--budget` fits an outline into a number of tokens, and says how many files and definitions it left out
- `--json` output with a published schema, version 1
- Suggestions with line ranges when `slice` does not find a name
- Layered TOML configuration and six presets. A `.symcut.toml` counts for its directory wherever symcut is
  started
- `refs` searches the whole root or only the files and directories it is given
- A built-in list of secret files that cannot be switched off. Worktrees that agents keep in
  `.claude/worktrees/`, `.codex/worktrees/` and `.gemini/worktrees/` are readable, the rest of those
  directories is not
- Confinement to `--root`, or to the current directory without it. Symlinks are never followed
- Bounded work on hostile input: a file made to hang the parser takes milliseconds
- `agent-guide` prints instructions for coding agents
- `symcut-core`, the same as a library
