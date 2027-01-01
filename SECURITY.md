# Security

## Reporting a vulnerability

Please use [private vulnerability reporting](https://github.com/solokern/symcut/security/advisories/new),
not a public issue. Include the command, the file names involved and what was printed. Do not
include a real secret.

A way past the security floor or out of the root, a crash or hang caused by a crafted file, and terminal
escapes in the output all count. The latest release gets the fixes.

## Threat model

symcut runs with the rights of the person or agent that starts it. It is built for the case where the
arguments cannot be trusted, because they come from a language model that has read a planted
instruction, and where the files cannot be trusted either, because the repository came from a
stranger.

| Threat | Answer |
|---|---|
| A request for `.env`, a key or a credential file | Refused by name, before the disk is consulted. The answer is the same whether or not the file exists |
| Another spelling: `.ENV`, `x/../.ssh`, look-alike or invisible characters | Paths are normalized and names are folded before they are compared |
| A symlink with an innocent name | Refused, whether it is the file or a directory on the way to it, and wherever it leads. Walks step over links and count them |
| A path outside the project | Refused, with the same answer whether or not the file exists. The project is `--root`, or the current directory without it |
| A file swapped for a link, a pipe or a device | Opened with `O_NOFOLLOW` and `O_NONBLOCK`, then checked and read through the same descriptor |
| A huge or growing file | Refused over 2 MiB, or over the configured limit, which cannot exceed 16 MiB |
| A list of paths for `--files-from` that names secrets, links or places outside | Each path passes the same checks as one that is typed, however long it is, and is refused with the same answer and exit code. After 20 refusals the others are only counted |
| A list that is itself a secret, a link or outside | The file with the list passes those checks too. Only `-`, standard input, is taken as it is |
| A list without an end, or made to be slow | Refused over 16 MiB, and cut after `max_files` paths. Directories in it are not walked, and each place on the disk is looked up once for many paths, whatever leads there |
| Source code made to hang or crash the parser | Work per byte is capped, parsing and scanning stop after 5 seconds, lines of 64 KiB or more are not parsed, trees are walked without recursion, and nesting is capped |
| A hostile `.symcut.toml` | It can only lower limits and add patterns. Unknown keys and links are refused |
| A `.symcut.toml` further down that denies files | Its patterns hold for its directory however symcut is started: from the top, with `--root`, or inside. One that cannot be read stops the command, so a broken deny list is not passed over. An outline that is full before its turn comes does not read anything in that directory |
| Escape sequences in source code or file names, or marks that turn the direction of text around, so that `rs.txt` reads as `txt.sr` | Both are removed from text output and error messages, and escaped in JSON |

symcut has no network code, starts no other program and writes no files. To work with git, it reads a list
of paths that you pipe in. Its own crates forbid
`unsafe`. The tree-sitter runtime, the grammars and, in the Linux binaries, the mimalloc allocator are C
code and are part of what you trust.

## The security floor

These rules are compiled in. No option, config file or preset removes them, and a test keeps this
list equal to the code. Letter case does not matter.

**Always refused**, for a file or directory anywhere in the path:

- Directories: `.ssh`, `.aws`, `.gnupg`, `.git`, `.codex`, `.claude`, `.gemini`, `.kube`, `.docker`,
  `keychains`, `.secret*`, `.credential*`
- Settings that hold passwords or tokens: `.env*`, `*.env`, `.netrc`, `_netrc`, `.npmrc`, `.pypirc`,
  `.pgpass`, `.my.cnf`, `.htpasswd`, `.vault-token`, `.s3cfg`, `.boto`, `.dockercfg`, `.claude.json*`,
  `gh/hosts.yml`, `auth.json`, `credentials.json`, `secrets.json`, `service-account*.json`
- Terraform state and variables: `*.tfstate`, `*.tfstate.*`, `*.tfvars`, `*.tfvars.json`
- Keys: `id_rsa*`, `id_ed25519*`, `id_ecdsa*`, `id_dsa*`, `*.pem`, `*.p8`, `*.key`, `*.p12`, `*.pfx`,
  `*.jks`, `*.keystore`, `*.keychain`, `*.keychain-db`, `*.kdbx`, `*.mobileprovision`
- Encrypted or marked files: `*.gpg`, `*.age`, `*.secret`, `*.secrets`

**Refused unless the file is source code**, for any name below the root, or in the path as typed:

- `*secret*`, `*credential*`

So `SecretStore.swift` and `secrets/rotate.py` can be read, while `secrets/config.yaml`,
`my-secrets.txt` and `secrets/deploy.sh` cannot. Shell scripts do not count as source code here,
because they often hold the values themselves.

A refusal prints `SECRET_DENIED` and exits with 3.

The names count above the root as well, except for the last two.

**The one exception** is for worktrees, which coding agents keep next to their logins. Paths inside
`.claude/worktrees/*/`, `.codex/worktrees/*/` and `.gemini/worktrees/*/` can be read, where `*` is the
name of one directory:

| Path | Answer |
|---|---|
| `.claude/worktrees/fix-login/src/app.ts` | Read, also when `.claude/worktrees/fix-login` is the root |
| `.claude/worktrees/fix-login/.env`, `.codex/worktrees/a1/auth.json` | Refused: all the rules above hold inside a worktree |
| `.claude.json`, `.claude/settings.json`, `.codex/auth.json`, `.gemini/oauth_creds.json` | Refused: not in a worktree |
| `.claude/worktrees`, `.claude/worktrees/notes.md` | Refused: beside the worktrees |
| `.claude/worktrees/fix-login/../../settings.json`, `.claude/worktrees/fix-login/../other/app.ts` | Refused: `..` may not step out of a worktree |

The exception holds for this spelling only, not for `.Claude/Worktrees`.

## What it does not do

- **Look inside files.** A token pasted into `config.ts` is source code to symcut and can appear in
  `slice` and `refs` output, as it would with `cat`. Outlines leave out the values of fields and
  constants, but show default arguments and the start of attributes. Use a secret scanner for that.
- **Restrict the agent.** An agent that may run `cat` can still run `cat`. symcut is a safer default,
  not a sandbox.
- **Question the root.** Whoever writes the command line chooses `--root`, and it may be any directory
  that the floor allows, or a link to one. To hold an agent to one project, set the current directory and
  do not let it pass `--root`.
- **Recognize hard links.** A hard link to a secret under a harmless name is, to the system, that
  harmless file.
- **Win every race with a local attacker.** The last part of a path cannot be swapped for a link. If
  someone else can replace a *directory* in the path between the check and the read, the read can end
  up elsewhere. Someone with that access can usually read the files already.

## Releases

Each archive has a SHA-256 checksum and a build provenance attestation, which ties it to a commit and
a workflow run in this repository:

```sh
gh attestation verify <archive> --repo solokern/symcut
```
