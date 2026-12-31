# Architecture

## Two crates

| Crate | Holds | Must not |
|---|---|---|
| [`symcut-core`](crates/symcut-core) | Paths, policy, parsing, outlines, slices, references | Print, exit, read settings, or use `unsafe` |
| [`symcut`](crates/symcut-cli) | Options, config layers, fitting output to a budget, text and JSON | Open files by itself, or decide what is secret |

The line between them is trust. Everything that protects the user is in the library, so that another
program built on it gets the same protection. Lints in [`Cargo.toml`](Cargo.toml) and
[`clippy.toml`](clippy.toml) enforce the right-hand column.

## The way through

```text
 arguments ──► config layers ──► Policy
                                   │
 path ──► Workspace::resolve ──► Target ──► read_regular_file ──► extract ──► report ──► fit ──► text
              denylist, root,      ▲          one descriptor       symbols                       or JSON
              deny patterns        │
 directory ──► walk ───────────────┘
```

### Paths: `workspace.rs`, `walk.rs`, `policy/`

A `Target` is a path that passed every check, and only `Workspace::resolve` and the walker make one.
Code that reads files takes a `Target`, so forgetting the check does not compile.

`resolve` judges a path twice: as it was written, and after its links are resolved. The walker is
written here rather than taken from a crate because each entry needs the same judgment, and because
what was left out has to be counted.

### Reading: `reader.rs`

One function opens files. `clippy.toml` forbids the standard ones everywhere else.

### Symbols: `extract/`

`extract` turns text into a tree of `Symbol`s: kind, name, signature, line range, children.

- **tree-sitter** for Swift, TypeScript, JavaScript, Rust, Python and Go. Each language is a function
  from a syntax node to a `Definition`. The traversal, the signature cleanup and the limits are shared.
- **`lines/`** for C, C++, Java, Kotlin, Blood and shell. `mask.rs` blanks out comments and strings,
  braces are paired once, and `head.rs` recognizes the words that begin a definition. This is less
  exact than a grammar, and much smaller than six more of them.

A syntax error does not stop an outline. tree-sitter recovers, and the result is marked
`partial parse`.

Small definitions such as fields are recorded as details: hidden in outlines, found by `slice`.

### References: `refs.rs`

Files are searched for the bytes of the name first, and only those that contain it are parsed. The
parse tells definitions, strings and comments apart and finds the enclosing symbol. Names are not
resolved: there is no import graph and no type information.

### Fitting: `fit.rs`

With a budget, every file gets its header first. Then files are opened one level at a time, as long as
there is room. So a tight budget gives a shallow view of everything rather than all of the first file.
Whatever is left out is counted.

### Output: `output.rs`, `render.rs`

Text and JSON are made from the same values. The JSON Schema is generated from their types, checked in
at [`schemas/v1.output.schema.json`](schemas/v1.output.schema.json) and compared in a test. Within
schema version 1, fields are only added.

## Rules that must hold

1. No setting removes a rule from the denylist. There is no function that could.
2. Every path is checked before and after links are resolved.
3. Every read goes through `read_regular_file`.
4. A repository's config can only tighten.
5. Work on hostile input is bounded: file size, file count, parse time, and 64 levels of nested definitions.
   No recursion over syntax trees.
6. Whatever an output limit leaves out is counted.
7. The same input gives the same output, whatever the number of threads.

[SECURITY.md](SECURITY.md) explains why. `crates/symcut-core/tests/security.rs` tests them.

## Performance

- Files are spread over up to 8 threads. Each thread makes a parser once per language and reuses it.
- There is no cache or index, so there is nothing to go stale. The [benchmarks](README.md#benchmarks)
  include process start.
- For scale: over a Cargo registry with 20,792 source files, one run of `refs` took 1.0 s and one of
  `outline` 7.9 s, on a 10-core Apple silicon Mac that was busy with other work.
- The binary is about 25 MB, nearly all of it grammar tables, and the Swift grammar is the largest.
  They are mapped from disk as needed.

## Adding a language

1. Add it to `language.rs` with its names and extensions.
2. With a grammar, add a file next to `extract/go.rs`. Without one, extend `extract/lines/head.rs`.
3. Add a fixture with the awkward parts of the language to `crates/symcut-core/tests/fixtures`, run
   `UPDATE_GOLDEN=1 cargo test -p symcut-core --test golden`, and read the listing line by line.
