# Changelog

All notable changes to this project are listed here. Versions follow
[Semantic Versioning](https://semver.org).

## Unreleased

- `outline` stops reading when its output is full, so large repositories take no longer than small ones. It
  says so at the end, and with `stopped_early` and `hint` in JSON
- `--files-from <list>` for `outline` and `refs` takes the files from a list or from standard input, with `-0`
  for lists from `git diff -z`. Every path in it passes the same checks as one that is typed
- `refs` is faster in large repositories and holds only a few files in memory at a time
- A walk that `max_files` cuts short keeps the first files in path order. Before, files came before
  directories
- Marks that turn the direction of text around are left out of text and messages, and escaped in JSON
- Files in an outline with a budget are always the first ones. Before, a later file with a shorter name could
  take the place of one that did not fit
- `refs` finds the definition on a line of 64 KiB or more behind any number of uses
- Nothing is behind a file: `a.rs/../b.rs` does not exist. On macOS it did, and a link after such a `..` was
  not noticed
- Rules of a directory behind a link are not read, also not for a path that does not exist
- `symcut-core`: `Workspace::outline_until`, `outline_listed`, `refs_listed`, `path_list`, `PathList` and
  `alters_display`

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
