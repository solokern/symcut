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
[measurements below](#benchmarks) that is 53–99% less text than `cat`. It needs no index, no
language server and no network, and it refuses to read secrets.

## Ten seconds of symcut

Before, a question about one method costs the whole file: `cat pipeline.py` prints 129 lines,
about 940 tokens. After, the outline costs about 330, and the method itself about 80:

```console
$ symcut outline pipeline.py
pipeline.py (129 lines, python)
 14 DEFAULT_BATCH_SIZE
 15 MAX_ATTEMPTS: int
 17 type Transform[T] = Callable[[T], Awaitable[T | None]]
 20-21 class PipelineError(Exception)
 24-31 @dataclass(slots=True, frozen=True) class Record
  26 key: str
  27 payload: dict[str, object]
  28 tags: frozenset[str]
  30-31 def with_tag(self, tag: str) -> Record
 34-37 class Sink(Protocol)
  35 async def write(self, batch: list[Record]) -> int
  37 async def close(self) -> None
 40-54 def retry(attempts: int = MAX_ATTEMPTS, *, base_delay: float = 0.1)
 57-114 class Pipeline
  58 concurrency
  60-70 def __init__(self, source: AsyncIterator[Record], sink: Sink, batch_size: int = DEFAULT_BATCH_SIZE) -> None
  72-74 def transform(self, function: Transform[Record]) -> Transform[Record]
  76-78 @cached_property def name(self) -> str
  80-82 @property def written(self) -> int
  84-86 @staticmethod def _chunks(records: list[Record], size: int) -> list[list[Record]]
  88-94 async def _apply(self, record: Record) -> Record | None
  96-98 @retry(attempts=3) async def _flush(self, batch: list[Record]) -> None
  100-114 async def run(self) -> int
 117-118 @overload def parse_tags(raw: str) -> frozenset[str]
 119-120 @overload def parse_tags(raw: None) -> None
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
| `symcut outline <path...>` | Signatures, attributes, fields and line ranges of files or directories |
| `symcut slice <file> <symbol>` | The source of one definition, `open` or `Store.open`, with its comment |
| `symcut refs <symbol> [path...]` | Each use of a name, by file, with the definition around it. Everywhere, or only in these files and directories |
| `symcut outline --files-from -`, `symcut refs <symbol> --files-from -` | The same for the files that another program names |
| `symcut config --show` | The settings in force and where each comes from |
| `symcut agent-guide` | Instructions for `AGENTS.md`, `CLAUDE.md` or `.cursorrules` |
| `symcut --schema` | The JSON Schema of `--json` output |

| Option | For | Does |
|---|---|---|
| `--root <dir>` | outline, slice, refs, config | Starts paths here and refuses everything outside. The current directory by default |
| `--json` | outline, slice, refs, config | Prints JSON with `"schema_version": 1` ([schema](schemas/v1.output.schema.json)) |
| `--preset <name>` | outline, slice, refs, config | `default`, `strict`, `ios`, `web`, `rust` or `python` |
| `--budget <tokens>` | outline | Fits the output into about this many tokens, folding fields and deep levels first |
| `--depth <n>`, `--max-lines <n>` | outline | Limit nesting and lines |
| `--files-from <list>` | outline, refs | Takes the files from a list, one path per line. `-` is standard input |
| `-0`, `--null` | outline, refs | The list separates paths with NUL bytes, as `git diff -z` does |
| `--lang <lang,...>` | outline, refs | Only these languages |
| `--lang <lang>` | outline, slice, refs | The language of a file whose extension says nothing: `bin/deploy --lang shell` |
| `--context <n>` | slice | Adds lines before and after |
| `--max <n>` | refs | Limits the number of references |

`agent-guide` and `--schema` take no options.

Nothing is cut silently: folded definitions show as `(+3)`, and whatever a limit leaves out is
counted, as in `… 13 files and 75 definitions omitted`. When the output is full before the last file, the
rest is not read, and the count starts with `at least`. A name that `slice` does not find comes back
with suggestions, as in `similar: InventoryStore.reserve (82-103)`.

| Exit code | Meaning |
|--:|---|
| 0 | Done |
| 1 | No such file or symbol, or the file cannot be read |
| 2 | Wrong usage, an unknown language, or a file that is not text |
| 3 | Refused: a secret, a symlink, a path outside the root, a file over the size limit, or a bad config |

## Large repositories

An outline costs what it prints, not what the repository holds. The walk goes in path order and stops
when there is no room for another file:

```text
… at least 86 files omitted, walk stopped early (try a <subdir>, --files-from -, or raise --budget/--max-lines)
```

With `--json` that is `"stopped_early": true` and a `hint`. Where the walk stops does not depend on the
machine, so the same question gets the same answer.

To look only at what changed, pipe in a list. symcut starts no other program, git included:

```sh
git diff --name-only -z main...HEAD | symcut outline --files-from - -0
git diff --name-only -z main...HEAD | symcut refs Store --files-from - -0
git status --porcelain --no-renames -uall | cut -c4- | symcut outline --files-from -
```

- git names files from the top of the repository. Start symcut there, or add `--relative` to `git diff`.
- `-z` with `-0` is the safe pair. Without it, git puts quotes around names that are not plain ASCII.
- Files in other formats are passed over. Deleted files are counted, as in `skipped 2 missing`. With
  `--lang`, only those languages are read.
- Every path passes the same checks as one that is typed. A secret, a symlink or a path outside the root is
  reported and makes the exit code 3, and the other files are still shown.
- An empty list, or one without source code, is no error: the exit code is 0.
- A list holds at most 16 MiB and `max_files` paths, so a pipe without an end does no harm.

<!-- scale:start -->
| Command | 100 files | 1000 files | 10000 files | 100000 files |
|---|--:|--:|--:|--:|
| `symcut outline .` | 13.5 | 30.3 | 22.3 | 21.1 |
| `symcut outline . --budget 4000` | 13.2 | 18.4 | 13.1 | 12.2 |
| `symcut outline --files-from - <changed.txt` | 11.1 | 8.7 | 5.9 | 5.9 |
| `symcut slice packages/team000/module00/file000001.rs Store1.get3` | 8.7 | 7.9 | 5.6 | 5.1 |
| `symcut refs TargetSymbol` | 11.2 | 18.6 | 72.8 | 1224.0 |
| `symcut refs TargetSymbol --files-from - <changed.txt` | 10.3 | 7.7 | 5.5 | 5.6 |

Median milliseconds of 11 runs on Darwin arm64, including the start of the process. The files are made up, about 1.6 kB each. `changed.txt` names ten of them.
<!-- scale:end -->

Outlines and lists stay flat. `refs` has to read every file, so it grows with the repository. Other
programs kept this computer busy during the run: when it is quiet, `refs` over 10,000 files takes about
50 ms.

## Languages

| Read by | Languages |
|---|---|
| tree-sitter | Swift, TypeScript, TSX, JavaScript, JSX, Rust, Python, Go |
| Line scanner | C, C++, Java, Kotlin, Blood, shell scripts |

The scanner tracks comments, strings and braces but not grammar, so unusual code can slip past it.

Outlines keep what tells an agent how code is used: routes such as `@router.get("/items/{id}")`,
`@State`, `@UseGuards(AuthGuard)`, `#[derive(Serialize)]`, and the fields of a type. Compiler hints such
as `#[inline]` are dropped, and values are never shown for fields and constants.

## Teach your agent

Add this to `AGENTS.md`, `CLAUDE.md` or `.cursorrules`, or run `symcut agent-guide >> AGENTS.md`:

````markdown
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
````

## Benchmarks

Run `benches/run.sh` to repeat these on your machine. The files are this repository's own library
and its test fixtures.

<!-- bench:start -->
| Question | Command | Lines | Bytes | Tokens | Median ms | Saved |
|---|---|--:|--:|--:|--:|--:|
| What does this library define? | `find src -name '*.rs' -exec cat {} +` | 6,899 | 244,035 | 61,009 | 6.9 |  |
|  | `symcut outline src` | 400 | 22,099 | 5,525 | 10.6 | **91%** |
| The same, in 1,000 tokens | `find src -name '*.rs' -exec cat {} +` | 6,899 | 244,035 | 61,009 | 7.0 |  |
|  | `symcut outline src --budget 1000` | 57 | 2,576 | 644 | 10.8 | **99%** |
| What is in this Rust file? | `cat workspace.rs` | 452 | 16,338 | 4,085 | 4.2 |  |
|  | `symcut outline workspace.rs` | 39 | 2,002 | 501 | 6.3 | **88%** |
| How does this method work? | `cat workspace.rs` | 452 | 16,338 | 4,085 | 4.1 |  |
|  | `symcut slice workspace.rs Workspace.resolve` | 69 | 2,932 | 733 | 6.2 | **82%** |
| Which functions use this type? | `grep -rlw Skipped . \| xargs cat` | 1,403 | 49,134 | 12,284 | 7.8 |  |
|  | `symcut refs Skipped` | 21 | 861 | 216 | 6.7 | **98%** |
| Which lines mention this type? | `grep -rnw Skipped .` | 14 | 861 | 216 | 6.0 |  |
|  | `symcut refs Skipped` | 21 | 861 | 216 | 6.7 | **0%** |
| What is in this Swift file? | `cat InventoryStore.swift` | 155 | 4,415 | 1,104 | 4.2 |  |
|  | `symcut outline InventoryStore.swift` | 40 | 1,977 | 495 | 6.1 | **55%** |
| How does this method work? | `cat InventoryStore.swift` | 155 | 4,415 | 1,104 | 4.5 |  |
|  | `symcut slice InventoryStore.swift InventoryStore.reserve` | 23 | 866 | 217 | 6.4 | **80%** |
| What is in this TypeScript file? | `cat api-client.ts` | 143 | 4,333 | 1,084 | 4.5 |  |
|  | `symcut outline api-client.ts` | 44 | 2,047 | 512 | 6.0 | **53%** |
| What is in this Go file? | `cat scheduler.go` | 178 | 3,533 | 884 | 4.4 |  |
|  | `symcut outline scheduler.go` | 41 | 1,483 | 371 | 5.8 | **58%** |
| What is in this Python file? | `cat pipeline.py` | 129 | 3,755 | 939 | 4.4 |  |
|  | `symcut outline pipeline.py` | 28 | 1,330 | 333 | 5.8 | **65%** |

symcut 0.1.0 on Darwin arm64. Tokens are bytes ÷ 4. Times are medians of 31 runs and include starting the process.
<!-- bench:end -->

What the numbers say:

- The larger the file, the more an outline saves. Files under 200 lines save 53–65%, with every field
  and attribute shown. `--depth 1` or `--budget` saves more.
- `refs` prints about as much as `grep -n`. It saves the next step, opening files to see which
  function each line belongs to.
- symcut starts, parses and exits within a few milliseconds of `cat`.

## Configuration

Settings come in layers, and later layers win:

1. Built-in defaults
2. Your file: `$XDG_CONFIG_HOME/symcut/config.toml`. Without that variable, macOS looks in
   `~/Library/Application Support/symcut/` first, and every system in `~/.config/symcut/`
3. The repository's `.symcut.toml` files, from its top directory down to where symcut starts
4. Command-line options

```toml
preset = "web"

[limits]
max_lines = 400          # lines printed by outline
budget = 2000            # tokens printed by outline, unlimited by default
depth = 3                # levels printed by outline, unlimited by default
max_refs = 50            # references printed by refs
max_file_bytes = 2097152 # larger files are refused, 16 MiB at most
max_files = 100000       # a directory walk or a list of paths stops here

[paths]
ignore = ["vendor/", "*.gen.ts"] # left out of walks, readable when named
deny = ["customers/"]            # never read
```

Patterns are written as in `.gitignore`. Unknown keys are errors. A repository may be written by a
stranger, so `.symcut.toml` can only lower limits and add patterns. Within one file, what `[limits]` says
replaces what `preset` says.

A `.symcut.toml` further down counts too: its `ignore` and `deny`, and those of its `preset`, hold for its
directory. `symcut outline sub --root .` leaves out what `cd sub && symcut outline .` does. Its limits
apply only when symcut starts there, since they are about the output as a whole.

Walks respect `.gitignore` and leave out hidden files and directories such as `node_modules` and
`target`.

## Security

Agents pass on paths that a prompt or a repository may have planted. symcut has a floor that no
option, config file or preset can lower:

- **Secrets are refused.** `.env*`, `.ssh`, `.aws`, `*.pem`, `*.key`, `credentials.json` and
  [more](SECURITY.md#the-security-floor) are never opened. Below the root,
  names with `secret` or `credential` in them are refused too, unless the file is source code.
- **The root is a boundary.** That is `--root`, or the current directory without it. `..` does not lead
  out, and a symlink is refused wherever it leads.
- **Agents can work in their worktrees.** `.claude`, `.codex` and `.gemini` are refused, except for
  what is inside `.claude/worktrees/<name>/` and the like, where the same rules hold as anywhere.
- **A list is no way around it.** Paths from `--files-from` are checked one by one like those that are
  typed, and so is the file that holds the list.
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
