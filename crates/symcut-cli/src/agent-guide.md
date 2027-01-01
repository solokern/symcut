## Reading code with symcut

Use `symcut` before you read a source file in full. It prints signatures and line ranges
instead of bodies, usually for a small fraction of the tokens.

1. `symcut outline <path...>` shows what files or directories define. Start here.
2. `symcut slice <file> <symbol>` prints one definition. Qualify the name when needed:
   `Store.open`.
3. `symcut refs <symbol> [path...]` shows each use and the definition around it. Without a path
   it searches everything below the current directory.

- Line numbers are 1-based and match the file, so `40-58` can go straight to an editor.
- `(+3)` means three nested definitions are folded. Raise `--depth`, or slice the symbol.
- Large directory: add `--budget 2000` to cap the output at about 2000 tokens.
- `walk stopped early` means the output was full before the last file. Outline a subdirectory.
- Only what changed: `git diff --relative --name-only main...HEAD | symcut outline --files-from -`.
  `symcut refs <symbol> --files-from -` works the same way. `skipped 2 missing` are deleted files.
- Only one language: add `--lang ts`. A file without an extension needs it too: `--lang shell`.
- Paths cannot leave the current directory. For another project: add `--root <dir>`.
- To process the output in a program: add `--json`.
- Read the whole file only when you need most of it, or for formats symcut does not know.
- Exit codes: 0 ok, 1 not found, 2 bad usage, 3 refused by policy. After a 3, do not open the
  file another way: it is a secret, a symlink, or outside the allowed root.
