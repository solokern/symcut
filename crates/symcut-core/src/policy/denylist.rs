//! The security floor: names that are refused whatever the configuration says.
//!
//! There is no way to remove a rule at run time. Configuration can only add patterns of its
//! own through [`Policy::deny`](crate::Policy::deny).

use std::{borrow::Cow, fmt};

/// A pattern for one component of a path, or for a file in a certain directory. Written in
/// lowercase, matched in any letter case.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Rule {
    /// The whole name.
    Exact(&'static str),
    /// `name*`
    Prefix(&'static str),
    /// `*name`
    Suffix(&'static str),
    /// `start*end`
    Between(&'static str, &'static str),
    /// `*word*`
    Contains(&'static str),
    /// `directory/name`, for a name that is harmless elsewhere.
    Within(&'static str, &'static str),
}

impl Rule {
    /// `parent` is the name of the directory, when it is known.
    fn matches(self, parent: Option<&str>, folded: &str) -> bool {
        match self {
            Self::Exact(name) => folded == name,
            Self::Prefix(start) => folded.starts_with(start),
            Self::Suffix(end) => folded.ends_with(end),
            Self::Between(start, end) => folded
                .strip_prefix(start)
                .is_some_and(|rest| rest.ends_with(end)),
            Self::Contains(word) => folded.contains(word),
            Self::Within(directory, name) => parent == Some(directory) && folded == name,
        }
    }
}

/// The rule as a glob, for documentation and `symcut config --show`.
impl fmt::Display for Rule {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Exact(name) => f.write_str(name),
            Self::Prefix(start) => write!(f, "{start}*"),
            Self::Suffix(end) => write!(f, "*{end}"),
            Self::Between(start, end) => write!(f, "{start}*{end}"),
            Self::Contains(word) => write!(f, "*{word}*"),
            Self::Within(directory, name) => write!(f, "{directory}/{name}"),
        }
    }
}

/// Tier 1: refused anywhere in a path, for files and directories, whatever the extension.
pub const ALWAYS_DENIED: &[Rule] = &[
    Rule::Exact(".ssh"),
    Rule::Exact(".aws"),
    Rule::Exact(".gnupg"),
    Rule::Exact(".git"),
    Rule::Exact(".codex"),
    Rule::Exact(".claude"),
    Rule::Exact(".gemini"),
    Rule::Prefix(".claude.json"),
    Rule::Exact(".kube"),
    Rule::Exact(".docker"),
    Rule::Exact("keychains"),
    Rule::Exact(".netrc"),
    Rule::Exact("_netrc"),
    Rule::Exact(".npmrc"),
    Rule::Exact(".pypirc"),
    Rule::Exact(".pgpass"),
    Rule::Exact(".my.cnf"),
    Rule::Exact(".htpasswd"),
    Rule::Exact(".vault-token"),
    Rule::Exact(".s3cfg"),
    Rule::Exact(".boto"),
    Rule::Exact(".dockercfg"),
    Rule::Within("gh", "hosts.yml"),
    Rule::Prefix(".env"),
    Rule::Suffix(".env"),
    Rule::Prefix(".secret"),
    Rule::Prefix(".credential"),
    Rule::Prefix("id_rsa"),
    Rule::Prefix("id_ed25519"),
    Rule::Prefix("id_ecdsa"),
    Rule::Prefix("id_dsa"),
    Rule::Suffix(".pem"),
    Rule::Suffix(".p8"),
    Rule::Suffix(".key"),
    Rule::Suffix(".p12"),
    Rule::Suffix(".pfx"),
    Rule::Suffix(".jks"),
    Rule::Suffix(".keystore"),
    Rule::Suffix(".keychain"),
    Rule::Suffix(".keychain-db"),
    Rule::Suffix(".kdbx"),
    Rule::Suffix(".mobileprovision"),
    Rule::Suffix(".gpg"),
    Rule::Suffix(".age"),
    Rule::Suffix(".secret"),
    Rule::Suffix(".secrets"),
    Rule::Exact("auth.json"),
    Rule::Exact("credentials.json"),
    Rule::Exact("secrets.json"),
    Rule::Between("service-account", ".json"),
    Rule::Suffix(".tfstate"),
    Rule::Contains(".tfstate."),
    Rule::Suffix(".tfvars"),
    Rule::Suffix(".tfvars.json"),
];

/// Tier 2: refused below the root unless the file is source code. `SecretStore.swift` is code,
/// `my-secrets.yaml` and `secrets/deploy.sh` are not.
pub const DENIED_UNLESS_SOURCE: &[Rule] = &[Rule::Contains("secret"), Rule::Contains("credential")];

/// Where coding agents keep worktrees, next to their logins. The way into one, as in
/// `.claude/worktrees/<name>/src`, is the only exception to tier 1. Names from `<name>` on are
/// judged as anywhere else, and so is everything beside these directories.
pub const WORKTREE_PARENTS: &[&str] =
    &[".claude/worktrees", ".codex/worktrees", ".gemini/worktrees"];

/// True for a name that no part of a path may have, except on the way into one of the
/// [`WORKTREE_PARENTS`].
#[must_use]
pub fn is_always_denied(name: &str) -> bool {
    matches_any(ALWAYS_DENIED, None, name)
}

/// Like [`is_always_denied`], for a name whose directory is known. Only this finds the names
/// that are secret in one place and harmless in others, such as `gh/hosts.yml`.
#[must_use]
pub fn is_always_denied_in(directory: &str, name: &str) -> bool {
    matches_any(ALWAYS_DENIED, Some(directory), name)
}

/// True for a directory in [`WORKTREE_PARENTS`]. Spelled exactly: an exception is not guessed at.
pub(crate) fn is_worktree_parent(directory: &str, name: &str) -> bool {
    let mut parents = WORKTREE_PARENTS.iter();
    parents.any(|parent| parent.split_once('/') == Some((directory, name)))
}

/// True for a name that rules out everything but source code at or below it.
#[must_use]
pub fn is_denied_unless_source(name: &str) -> bool {
    matches_any(DENIED_UNLESS_SOURCE, None, name)
}

fn matches_any(rules: &[Rule], directory: Option<&str>, name: &str) -> bool {
    let folded = fold(name);
    let directory = directory.map(fold);
    let mut rules = rules.iter();
    rules.any(|rule| rule.matches(directory.as_deref(), &folded))
}

/// Folds names the way case-insensitive file systems compare them, so that `.ENV`, `.ſsh`
/// (long s) and `.s\u{200c}sh` (invisible joiner) cannot stand in for a denied name.
fn fold(name: &str) -> Cow<'_, str> {
    if name.is_ascii() {
        return if name.bytes().any(|b| b.is_ascii_uppercase()) {
            Cow::Owned(name.to_ascii_lowercase())
        } else {
            Cow::Borrowed(name)
        };
    }
    let visible = name.chars().filter(|c| !is_invisible(*c));
    let upper = visible.flat_map(char::to_uppercase);
    Cow::Owned(upper.flat_map(char::to_lowercase).collect())
}

/// Characters that HFS+ skips when it compares names.
fn is_invisible(c: char) -> bool {
    matches!(
        c,
        '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}'
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn denied_names() {
        for name in [
            ".env",
            ".env.local",
            ".ENV",
            "prod.env",
            "a.pem",
            "AuthKey.p8",
            "tls.KEY",
            "x.p12",
            ".ssh",
            ".aws",
            ".gnupg",
            ".git",
            ".codex",
            ".claude",
            ".gemini",
            ".Gemini",
            ".claude.json",
            ".Claude.json.backup",
            ".kube",
            ".docker",
            ".dockercfg",
            "Keychains",
            "login.keychain-db",
            "old.keychain",
            ".netrc",
            "_netrc",
            ".npmrc",
            ".pypirc",
            ".pgpass",
            ".my.cnf",
            ".htpasswd",
            ".vault-token",
            ".s3cfg",
            ".boto",
            "terraform.tfstate",
            "terraform.tfstate.backup",
            "prod.TFVARS",
            "prod.auto.tfvars.json",
            "id_rsa.pub",
            "id_ed25519",
            "id_ecdsa_sk",
            "id_dsa",
            "a.pfx",
            "a.jks",
            "a.keystore",
            "a.kdbx",
            "a.mobileprovision",
            "a.gpg",
            "a.age",
            "a.secret",
            "a.secrets",
            ".secrets",
            ".credentials",
            "auth.json",
            "Credentials.JSON",
            "secrets.json",
            "service-account-prod.json",
            ".\u{17f}sh",
            ".s\u{200c}sh",
            ".\u{212a}ube",
        ] {
            assert!(is_always_denied(name), "{name}");
        }
    }

    #[test]
    fn harmless_names() {
        for name in [
            "environment.ts",
            "env.rs",
            "keys.rs",
            "keyboard.swift",
            "gitlog.go",
            ".github",
            ".gitignore",
            "SecretStore.swift",
            "CredentialManager.ts",
            "service-account.ts",
            "author.json",
            "straße.rs",
            "claude.rs",
            "gemini.ts",
            ".geminiignore",
            "netrc.go",
            "tfstate.go",
            "tfvars.py",
            "hosts.yml",
        ] {
            assert!(!is_always_denied(name), "{name}");
        }
    }

    #[test]
    fn some_names_are_denied_in_one_directory_only() {
        assert!(is_always_denied_in("gh", "hosts.yml"));
        assert!(is_always_denied_in("GH", "Hosts.yml"));
        assert!(!is_always_denied_in("ansible", "hosts.yml"));
        assert!(!is_always_denied_in("gh", "hosts.go"));
        assert!(is_always_denied_in("anywhere", ".env"));
    }

    #[test]
    fn worktrees_are_an_exception_in_one_spelling_only() {
        for home in [".claude", ".codex", ".gemini"] {
            assert!(is_always_denied(home));
            assert!(is_worktree_parent(home, "worktrees"), "{home}");
            assert!(!is_worktree_parent(home, "Worktrees"), "{home}");
            assert!(!is_worktree_parent(home, "worktree"), "{home}");
        }
        assert!(!is_worktree_parent(".Claude", "worktrees"));
        assert!(!is_worktree_parent(".ssh", "worktrees"));
        assert!(!is_worktree_parent("", "worktrees"));
    }

    #[test]
    fn suspicious_words_are_found_anywhere_in_a_name() {
        for name in [
            "my-secrets.yaml",
            "aws_CREDENTIAL",
            "secret.toml",
            "SecretStore.swift",
        ] {
            assert!(is_denied_unless_source(name), "{name}");
        }
        assert!(!is_denied_unless_source("secrecy.rs"));
    }

    #[test]
    fn rules_are_written_folded() {
        for rule in ALWAYS_DENIED.iter().chain(DENIED_UNLESS_SOURCE) {
            let shown = rule.to_string();
            assert_eq!(fold(&shown), shown, "a rule in capitals would never match");
        }
    }
}
