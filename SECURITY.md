# Security

## Reporting a vulnerability

Please use [private vulnerability reporting](https://github.com/solokern/symcut/security/advisories/new),
not a public issue. Include the command, the file names involved and what was printed. Do not
include a real secret.

A way past the security floor or `--root`, a crash or hang caused by a crafted file, and terminal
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
| A symlink with an innocent name | The path is checked again after its links are resolved. Walks never follow links |
| A path outside the project | Refused with `--root`. Use it whenever an agent supplies the paths |
| A file swapped for a link, a pipe or a device | Opened with `O_NOFOLLOW` and `O_NONBLOCK`, then checked and read through the same descriptor |
| A huge or growing file | Refused over 2 MiB, or over the configured limit, which cannot exceed 16 MiB |
| Source code made to hang or crash the parser | Parsing stops after 5 seconds, trees are walked without recursion, and nesting is capped |
| A hostile `.symcut.toml` | It can only lower limits and add patterns. Unknown keys and links are refused |
| Escape sequences in source code or file names | Control characters are removed from text output |

symcut has no network code, starts no other program and writes no files. Its own crates forbid
`unsafe`. The tree-sitter runtime and the grammars are C code and are part of what you trust.

## The security floor

These rules are compiled in. No option, config file or preset removes them, and a test keeps this
list equal to the code. Letter case does not matter.

**Always refused**, for a file or directory anywhere in the path:

- Directories: `.ssh`, `.aws`, `.gnupg`, `.git`, `.codex`, `.kube`, `.docker`, `keychains`,
  `.secret*`, `.credential*`
- Settings that hold passwords: `.env*`, `*.env`, `.netrc`, `.npmrc`, `.pypirc`, `.htpasswd`,
  `auth.json`, `credentials.json`, `secrets.json`, `service-account*.json`
- Keys: `id_rsa*`, `id_ed25519*`, `id_ecdsa*`, `id_dsa*`, `*.pem`, `*.p8`, `*.key`, `*.p12`, `*.pfx`,
  `*.jks`, `*.keystore`, `*.keychain`, `*.keychain-db`, `*.kdbx`, `*.mobileprovision`
- Encrypted or marked files: `*.gpg`, `*.age`, `*.secret`, `*.secrets`

**Refused unless the file is source code**, for any name below the root, or in the path as typed:

- `*secret*`, `*credential*`

So `SecretStore.swift` and `secrets/rotate.py` can be read, while `secrets/config.yaml`,
`my-secrets.txt` and `secrets/deploy.sh` cannot. Shell scripts do not count as source code here,
because they often hold the values themselves.

A refusal prints `SECRET_DENIED` and exits with 3.

## What it does not do

- **Look inside files.** A token pasted into `config.ts` is source code to symcut and can appear in
  `slice` and `refs` output, as it would with `cat`. Use a secret scanner for that.
- **Restrict the agent.** An agent that may run `cat` can still run `cat`. symcut is a safer default,
  not a sandbox.
- **Confine paths without `--root`.** The floor still holds, but any other file can be named.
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
