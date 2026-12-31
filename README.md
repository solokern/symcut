# symcut

**Outline, slice and search code by symbol, so that AI coding agents stop reading whole files.**

[![CI](https://github.com/solokern/symcut/actions/workflows/ci.yml/badge.svg)](https://github.com/solokern/symcut/actions/workflows/ci.yml)
[![crates.io](https://img.shields.io/crates/v/symcut.svg)](https://crates.io/crates/symcut)
[![docs.rs](https://img.shields.io/docsrs/symcut-core)](https://docs.rs/symcut-core)
[![Rust 1.89+](https://img.shields.io/badge/rust-1.89%2B-orange.svg)](Cargo.toml)
[![License: MIT or Apache-2.0](https://img.shields.io/badge/license-MIT%20or%20Apache--2.0-blue.svg)](#license)

symcut is a command-line tool and Rust library for macOS and Linux. It parses source code with
[tree-sitter](https://tree-sitter.github.io/) and prints only what a reader asked for: the
signatures in a file, the body of one function, or the places that use a name. In the
[measurements below](#benchmarks) that is 61–98% less text than `cat`. It needs no index, no
language server and no network, and it refuses to read secrets.

## Ten seconds of symcut

Before, a question about one method costs the whole file: `cat pipeline.py` prints 129 lines,
about 940 tokens. After, the outline costs about 280, and the method itself about 80:

```console
$ symcut outline pipeline.py
pipeline.py (129 lines, python)
 14 DEFAULT_BATCH_SIZE
 15 MAX_ATTEMPTS: int
 17 type Transform[T] = Callable[[T], Awaitable[T | None]]
 20-21 class PipelineError(Exception)
 24-31 class Record
  30-31 def with_tag(self, tag: str) -> Record
 34-37 class Sink(Protocol)
  35 async def write(self, batch: list[Record]) -> int
  37 async def close(self) -> None
 40-54 def retry(attempts: int = MAX_ATTEMPTS, *, base_delay: float = 0.1)
 57-114 class Pipeline
  60-70 def __init__(self, source: AsyncIterator[Record], sink: Sink, batch_size: int = DEFAULT_BATCH_SIZE) -> None
  72-74 def transform(self, function: Transform[Record]) -> Transform[Record]
  76-78 def name(self) -> str
  80-82 def written(self) -> int
  84-86 def _chunks(records: list[Record], size: int) -> list[list[Record]]
  88-94 async def _apply(self, record: Record) -> Record | None
  96-98 async def _flush(self, batch: list[Record]) -> None
  100-114 async def run(self) -> int
 117-118 def parse_tags(raw: str) -> frozenset[str]
 119-120 def parse_tags(raw: None) -> None
 121-124 def parse_tags(raw: str | None) -> frozenset[str] | None
 128 PROGRAM

$ symcut slice pipeline.py Pipeline._apply
pipeline.py:88-94 method Pipeline._apply
    async def _apply(self, record: Record) -> Record | None:
        current: Record | None = record
        for function in self._transforms:
            if current is None:
                return None
            current = await function(current)
        return current

$ symcut refs _apply
pipeline.py
 88 def [Pipeline] async def _apply(self, record: Record) -> Record | None:
 103 [Pipeline.run] result = await self._apply(record)
2 found, 14 files searched
```

Line numbers are those of the file, so they go straight into an editor or a patch.

## Install

```sh
brew install solokern/tap/symcut
```

```sh
cargo install symcut --locked
```

```sh
curl --proto '=https' --tlsv1.2 -LsSf https://github.com/solokern/symcut/releases/latest/download/symcut-installer.sh | sh
```

Releases hold binaries for macOS (Apple silicon and Intel) and static binaries for Linux (x86-64
and ARM64), with SHA-256 checksums and build provenance. To check a download:

```sh
gh attestation verify symcut-x86_64-unknown-linux-musl.tar.xz --repo solokern/symcut
```

## Commands

| Command | Prints |
|---|---|
| `symcut outline <path...>` | Signatures and line ranges of files or directories |
| `symcut slice <file> <symbol>` | The source of one definition, `open` or `Store.open` |
| `symcut refs <symbol>` | Each use of a name, by file, with the definition around it |
| `symcut config --show` | The settings in force and where each comes from |
| `symcut agent-guide` | Instructions for `AGENTS.md`, `CLAUDE.md` or `.cursorrules` |
| `symcut --schema` | The JSON Schema of `--json` output |

| Option | For | Does |
|---|---|---|
| `--root <dir>` | all | Starts paths here and refuses everything outside |
| `--json` | all | Prints JSON with `"schema_version": 1` ([schema](schemas/v1.output.schema.json)) |
| `--preset <name>` | all | `default`, `strict`, `ios`, `web`, `rust` or `python` |
| `--budget <tokens>` | outline | Fits the output into about this many tokens, folding deep levels first |
| `--depth <n>`, `--max-lines <n>` | outline | Limit nesting and lines |
| `--lang <lang,...>` | outline, refs | Only these languages |
| `--context <n>` | slice | Adds lines before and after |
| `--max <n>` | refs | Limits the number of references |

Nothing is cut silently: folded definitions show as `(+3)`, and whatever a limit leaves out is
counted.

| Exit code | Meaning |
|--:|---|
| 0 | Done |
| 1 | No such file or symbol, or the file cannot be read |
| 2 | Wrong usage, an unknown language, or a file that is not text |
| 3 | Refused: a secret, a path outside `--root`, a file over the size limit, or a bad config |

## Languages

| Read by | Languages |
|---|---|
| tree-sitter | Swift, TypeScript, TSX, JavaScript, JSX, Rust, Python, Go |
| Line scanner | C, C++, Java, Kotlin, Blood, shell scripts |

The scanner tracks comments, strings and braces but not grammar, so unusual code can slip past it.

## Teach your agent

Add this to `AGENTS.md`, `CLAUDE.md` or `.cursorrules`, or run `symcut agent-guide >> AGENTS.md`:

````markdown
## Reading code with symcut

Use `symcut` before you read a source file in full. It prints signatures and line ranges
instead of bodies, usually for a small fraction of the tokens.

1. `symcut outline <path...>` shows what files or directories define. Start here.
2. `symcut slice <file> <symbol>` prints one definition. Qualify the name when needed:
   `Store.open`.
3. `symcut refs <symbol> --root <dir>` shows each use and the definition around it.

- Line numbers are 1-based and match the file, so `40-58` can go straight to an editor.
- `(+3)` means three nested definitions are folded. Raise `--depth`, or slice the symbol.
- Large directory: add `--budget 2000` to cap the output at about 2000 tokens.
- Only one language: add `--lang ts`. For scripts: add `--json`.
- Read the whole file only when you need most of it, or for formats symcut does not know.
- Exit codes: 0 ok, 1 not found, 2 bad usage, 3 refused by policy. After a 3, do not open the
  file another way: it is a secret, or it is outside the allowed root.
````

## Benchmarks

Run `benches/run.sh` to repeat these on your machine. The files are this repository's own library
and its test fixtures.

<!-- bench:start -->
| Question | Command | Lines | Bytes | Tokens | Median ms | Saved |
|---|---|--:|--:|--:|--:|--:|
| What does this library define? | `find src -name '*.rs' -exec cat {} +` | 4,576 | 155,300 | 38,825 | 7.7 |  |
|  | `symcut outline src` | 323 | 17,041 | 4,261 | 10.2 | **89%** |
| The same, in 1,000 tokens | `find src -name '*.rs' -exec cat {} +` | 4,576 | 155,300 | 38,825 | 7.9 |  |
|  | `symcut outline src --budget 1000` | 51 | 2,746 | 687 | 10.6 | **98%** |
| What is in this Rust file? | `cat workspace.rs` | 295 | 9,662 | 2,416 | 4.9 |  |
|  | `symcut outline workspace.rs` | 23 | 1,163 | 291 | 6.7 | **88%** |
| How does this method work? | `cat workspace.rs` | 295 | 9,662 | 2,416 | 5.0 |  |
|  | `symcut slice workspace.rs Workspace.resolve` | 46 | 1,954 | 489 | 6.8 | **80%** |
| Which functions use this type? | `grep -rlw Skipped . \| xargs cat` | 916 | 30,437 | 7,610 | 9.7 |  |
|  | `symcut refs Skipped` | 17 | 687 | 172 | 8.0 | **98%** |
| Which lines mention this type? | `grep -rnw Skipped .` | 11 | 652 | 163 | 7.0 |  |
|  | `symcut refs Skipped` | 17 | 687 | 172 | 8.3 | **-5%** |
| What is in this Swift file? | `cat InventoryStore.swift` | 155 | 4,415 | 1,104 | 5.5 |  |
|  | `symcut outline InventoryStore.swift` | 28 | 1,508 | 377 | 7.8 | **66%** |
| How does this method work? | `cat InventoryStore.swift` | 155 | 4,415 | 1,104 | 6.1 |  |
|  | `symcut slice InventoryStore.swift InventoryStore.reserve` | 23 | 866 | 217 | 8.2 | **80%** |
| What is in this TypeScript file? | `cat api-client.ts` | 143 | 4,333 | 1,084 | 8.6 |  |
|  | `symcut outline api-client.ts` | 30 | 1,710 | 428 | 11.2 | **61%** |
| What is in this Go file? | `cat scheduler.go` | 178 | 3,533 | 884 | 5.4 |  |
|  | `symcut outline scheduler.go` | 29 | 1,207 | 302 | 6.6 | **66%** |
| What is in this Python file? | `cat pipeline.py` | 129 | 3,755 | 939 | 5.3 |  |
|  | `symcut outline pipeline.py` | 24 | 1,125 | 282 | 6.8 | **70%** |

symcut 0.1.0 on Darwin arm64. Tokens are bytes ÷ 4. Times are medians of 31 runs and include starting the process.
<!-- bench:end -->

What the numbers say:

- The larger the file, the more an outline saves. Files under 200 lines save 60–70%.
- `refs` prints about as much as `grep -n`. It saves the next step, opening files to see which
  function each line belongs to.
- symcut starts, parses and exits within a few milliseconds of `cat`.

## Configuration

Settings come in layers, and later layers win:

1. Built-in defaults
2. Your file: `$XDG_CONFIG_HOME/symcut/config.toml`. Without that variable, macOS looks in
   `~/Library/Application Support/symcut/` first, and every system in `~/.config/symcut/`
3. The repository's `.symcut.toml` files, from its top directory down
4. Command-line options

```toml
preset = "web"

[limits]
max_lines = 400          # lines printed by outline
budget = 2000            # tokens printed by outline, unlimited by default
depth = 3                # levels printed by outline, unlimited by default
max_refs = 50            # references printed by refs
max_file_bytes = 2097152 # larger files are refused, 16 MiB at most
max_files = 100000       # a directory walk stops here

[paths]
ignore = ["vendor/", "*.gen.ts"] # left out of walks, readable when named
deny = ["customers/"]            # never read
```

Patterns are written as in `.gitignore`. Unknown keys are errors. A repository may be written by a
stranger, so `.symcut.toml` can only lower limits and add patterns.

Walks respect `.gitignore` and leave out hidden files and directories such as `node_modules` and
`target`.

## Security

Agents pass on paths that a prompt or a repository may have planted. symcut has a floor that no
option, config file or preset can lower:

- **Secrets are refused.** `.env*`, `.ssh`, `.aws`, `*.pem`, `*.key`, `credentials.json` and
  [more](SECURITY.md#the-security-floor) are never opened. Below the root,
  names with `secret` or `credential` in them are refused too, unless the file is source code.
- **`--root` is a boundary.** Neither `..` nor a symlink leads out of it.
- **One guarded read.** Each file is opened once, without following links, and must be a regular
  file within the size limit.

symcut recognizes secrets by name. A password pasted into a source file is source code to it. See
[SECURITY.md](SECURITY.md) for the threat model and how to report a problem.

## Library

```toml
[dependencies]
symcut-core = "0.1"
```

[`symcut-core`](crates/symcut-core) has the same outlines, slices, references and security floor. It
never prints, never exits, and contains no `unsafe` code.

## Questions

**How is this different from ripgrep?** ripgrep finds text. symcut knows where a definition starts
and ends, and which one a line belongs to.

**From ctags?** ctags writes an index for an editor to jump with. symcut reads the files as they are
now and prints signatures that are useful by themselves.

**From a language server?** A language server resolves types and imports, and has to be set up and
started for each project. `symcut refs` matches names, so two methods called `open` are not told
apart.

**Does it send anything anywhere?** No. It has no network code and no telemetry.

## More

[Architecture](ARCHITECTURE.md) · [Contributing](CONTRIBUTING.md) · [Changelog](CHANGELOG.md) ·
[Security](SECURITY.md) · [llms.txt](llms.txt)

## License

[MIT](LICENSE-MIT) or [Apache-2.0](LICENSE-APACHE), at your option.
