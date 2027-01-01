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

### Paths: `workspace.rs`, `names.rs`, `trail.rs`, `walk.rs`, `select.rs`, `policy/`

A `Target` is a path that passed every check, and only `Workspace::resolve` and the walker make one.
Code that reads files takes a `Target`, so forgetting the check does not compile.

`resolve` judges a path as it was written, refuses it when a symlink is on the way, and judges the place
that the system finds for it. Links above the root are the one exception, because `/tmp` is a link on
macOS. What names alone can tell is in `names.rs`. It is asked about every path, also about one that is
too long to open: padding must not turn a refusal into a missing file.

`trail.rs` follows a path on the disk one name at a time and remembers each place. `a/../a/../b.rs` looks
at `a` once, and so do a thousand paths below it, so the time for a list grows with its length and not with
the depth of the directories it names. What was remembered is dropped after 1,024 paths. The walker is written here rather than taken from a crate because each entry needs the same
judgment, and because what was left out has to be counted. `select.rs` turns the paths given to
`outline` and `refs` into files, so both take them alike.

A directory may bring its own rules (`policy/local.rs`). The walker sees such a file in the listing it
has read anyway, so directories without one cost nothing. `resolve` looks for one in each directory
between the root and the path, up to the first name that is missing, a file or a link.

Both the walk and `select.rs` are iterators, so nothing is listed before somebody asks for the next file. The
entries of a directory are sorted so that going into each subdirectory as it comes yields files in path
order (`a.rs` before `a/b.rs`). That makes "the first 400 files" mean something without knowing the rest.

A list of paths (`list.rs`) is read whole, up to 16 MiB, before anything in it is looked at. Its paths go
through `resolve` like any other. They differ in what counts as a mistake: a diff names deleted files and
other formats as a matter of course, so those are not errors, and refusals still are.

### Reading: `reader.rs`

One function opens files. `clippy.toml` forbids the standard ones everywhere else.

### Symbols: `extract/`

`extract` turns text into a tree of `Symbol`s: kind, name, attributes, signature, line range, children,
and where the comment that documents it starts.

- **tree-sitter** for Swift, TypeScript, JavaScript, Rust, Python and Go. Each language is a function
  from a syntax node to a `Definition`. The traversal (`visit.rs`), the comments and attributes before a
  definition (`leading.rs`), the signature cleanup and the limits are shared.
- **`lines/`** for C, C++, Java, Kotlin, Blood and shell. `mask.rs` blanks out comments and strings,
  braces are paired once, and `head.rs` recognizes the words that begin a definition. This is less
  exact than a grammar, and much smaller than six more of them. Text that opens a declaration on every
  line and never ends one would be read once per line, so the scanner counts its steps. It gives up at
  16 per byte, where real code takes less than ten.

`attrs.rs` decides which attributes are worth their tokens. `@app.get("/")`, `@State` and
`#[derive(Serialize)]` say what code does and are kept, shortened after the first argument. `#[inline]`
and `@discardableResult` speak to the compiler and are dropped.

A syntax error does not stop an outline. tree-sitter recovers, and the result is marked
`partial parse`. So is a file with a line of 64 KiB or more, as bundlers write them. Such lines are
stepped over, because parsing a megabyte of them takes hundreds of milliseconds and says nothing.

Fields, enum cases and other stored state are outlined with their types and without their values.
Local constants and the like are recorded as details: hidden in outlines, found by `slice`.

### Outlines: `outline.rs`

Files are read in waves of 64, 128 and so on up to 1,024, and after each wave the caller is asked whether
that is enough. The sizes are fixed, so what is read does not depend on the machine. One more file is
then looked for, to say with certainty whether the outline is cut short. If a directory brings rules that
cannot be read, everything found through the same path is taken back.

### References: `refs/`

Files are searched for the bytes of the name first, and only those that contain it are decoded and parsed. The
parse tells definitions, strings and comments apart and finds the enclosing symbol. Mentions are
grouped by line in one pass, and a line is judged once. Names are not resolved: there is no import
graph and no type information.

### Suggestions: `similar.rs`

When `slice` finds nothing, it names what comes closest, with line ranges: first the same name in
another letter case, then names within two typing errors, then names that contain the request.

### Fitting: `fit.rs`

With a budget, every file gets its header first. Then files are opened one level at a time, as long as
there is room. So a tight budget gives a shallow view of everything rather than all of the first file.
Fields come last, so that they never cost a method its place. Whatever is left out is counted, files and
definitions apart.

Since headers come first, the output is full as soon as one of them does not fit. That is when the library
is told to stop, and no later file is shown, so the files in an outline are always the first ones. The room
for what surrounds the files is measured on the real closing lines or JSON, with the largest numbers they can
have.

### Output: `output.rs`, `render.rs`

Text and JSON are made from the same values. Characters that alter how a terminal shows the rest, such as
escapes and the marks that turn the direction of text around, are left out of text and escaped in JSON. The JSON Schema is generated from their types, checked in
at [`schemas/v1.output.schema.json`](schemas/v1.output.schema.json) and compared in a test. Within
schema version 1, fields are only added.

## Rules that must hold

1. No setting removes a rule from the denylist. There is no function that could. The one exception, for
   the worktrees of agents, is compiled in as well.
2. Every path is checked as written and again as the system resolves it, and no symlink below the root is
   followed.
3. Every read goes through `read_regular_file`.
4. A repository's config can only tighten.
5. Work on hostile input is bounded: file size, file count, list size, steps per byte, parse time, and 64 levels of
   nested definitions. No recursion over syntax trees. `crates/symcut-core/tests/adversarial.rs` holds
   input that was once slow.
6. Whatever an output limit leaves out is counted. Where the walk stopped early, the count is a lower bound
   and the output says so.
7. The same input gives the same output, whatever the number of threads.

[SECURITY.md](SECURITY.md) explains why. `crates/symcut-core/tests/security.rs` tests them.

## Performance

- Files are spread over up to 8 threads. Each thread makes one `Parser` and uses it for every file it
  gets. Going from one language to another only swaps the grammar, a pointer to a static table.
- The static Linux binary brings its own allocator, mimalloc, for Rust and C code alike. The one in musl
  has a single lock, and more threads made symcut slower instead of faster.
- `outline` stops when its output is full, so its time and memory do not grow with the repository.
- `refs` has to open every file, and that is most of its time. The walk runs while files are read, a fixed
  number of files is held at a time, and only four threads open files on macOS, where more get in each
  other's way in the kernel. The others help to parse.
- There is no cache or index, so there is nothing to go stale. The [benchmarks](README.md#benchmarks)
  include process start.
- [Large repositories](README.md#large-repositories) has measurements with up to 100,000 files.
- The binary is about 25 MB, nearly all of it grammar tables, and the Swift grammar is the largest.
  They are mapped from disk as needed.

## Adding a language

1. Add it to `language.rs` with its names and extensions.
2. With a grammar, add a file next to `extract/go.rs`. Without one, extend `extract/lines/head.rs`.
3. Add a fixture with the awkward parts of the language to `crates/symcut-core/tests/fixtures`, run
   `UPDATE_GOLDEN=1 cargo test -p symcut-core --test golden`, and read the listing line by line.
