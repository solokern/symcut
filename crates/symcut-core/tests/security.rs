//! The security floor, seen through the public API.

#![allow(
    clippy::unwrap_used,
    reason = "a test should stop at the first surprise"
)]

use std::{
    fs,
    os::unix::fs::symlink,
    path::{Path, PathBuf},
};
use symcut_core::{Policy, Workspace};
use tempfile::TempDir;

const LEAK: &str = "fn hunter2() {}\n";

struct Project(TempDir);

impl Project {
    fn new(files: &[&str]) -> Self {
        let project = Self(tempfile::tempdir().unwrap());
        for file in files {
            project.write(file, LEAK);
        }
        project
    }

    fn write(&self, file: &str, text: &str) {
        let path = self.path(file);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    fn path(&self, file: &str) -> PathBuf {
        self.0.path().join(file)
    }

    fn open(&self, root: &str) -> Workspace {
        Workspace::open(Some(&self.path(root)), Policy::default()).unwrap()
    }
}

/// The error code of a slice, or `OK`.
fn slice(workspace: &Workspace, path: impl AsRef<Path>) -> &'static str {
    workspace
        .slice(path, "hunter2", 0)
        .map_or_else(|e| e.code(), |_| "OK")
}

#[test]
fn tier_one_is_refused_for_every_extension_and_letter_case() {
    let names = [
        ".env",
        ".ENV.local",
        ".env.rs",
        "prod.env",
        "tls.pem",
        "AuthKey.p8",
        "tls.KEY",
        "id.p12",
        "a.pfx",
        "a.jks",
        "a.keystore",
        "a.kdbx",
        "a.gpg",
        "a.age",
        "a.secret",
        "a.secrets",
        "a.mobileprovision",
        ".netrc",
        ".npmrc",
        ".pypirc",
        ".htpasswd",
        "id_rsa",
        "id_ed25519.rs",
        "id_ecdsa",
        "id_dsa.pub",
        "auth.json",
        "Credentials.json",
        "secrets.json",
        "service-account-prod.json",
        ".secrets/a.swift",
        ".credentials/a.rs",
        ".ssh/a.rs",
        ".aws/a.rs",
        ".gnupg/a.rs",
        ".git/a.rs",
        ".codex/a.rs",
        ".kube/a.rs",
        ".docker/a.rs",
        "Library/Keychains/a.rs",
        "deep/down/.SSH/a.rs",
    ];
    let project = Project::new(&names);
    let workspace = project.open(".");
    for name in names {
        assert_eq!(slice(&workspace, name), "SECRET_DENIED", "{name}");
        assert_eq!(
            slice(&workspace, project.path(name)),
            "SECRET_DENIED",
            "{name}"
        );
        let outline = workspace.outline(&[name], &[]);
        assert_eq!(outline.errors[0].code(), "SECRET_DENIED", "{name}");
    }
    let everything = workspace.outline(&["."], &[]);
    assert!(everything.files.is_empty(), "{:?}", everything.files);
    assert_eq!(workspace.refs("hunter2", &[]).unwrap().total(), 0);
}

#[test]
fn tier_two_spares_source_code_only() {
    let refused = [
        "my-secrets.yaml",
        "aws_credential.JSON",
        "secret.toml",
        "secret.plist",
        "secret.xml",
        "secret.ini",
        "secret.conf",
        "secret.cfg",
        "secret.txt",
        "deploy-secret.sh",
        "secret.zsh",
        "secret.bash",
        "secret.tfvars",
        "credentials",
        "secrets/config.yaml",
        "secrets/deploy.sh",
        "app/MySecrets/deep/values.yml",
    ];
    let allowed = [
        "Sources/SecretStore.swift",
        "src/CredentialManager.ts",
        "src/secret_store.rs",
        "secrets/plain.rs",
    ];
    let project = Project::new(&[&refused[..], &allowed[..]].concat());
    let workspace = project.open(".");
    for name in refused {
        assert_eq!(slice(&workspace, name), "SECRET_DENIED", "{name}");
    }
    for name in allowed {
        assert_ne!(slice(&workspace, name), "SECRET_DENIED", "{name}");
    }
    let walked = workspace.outline(&["."], &[]);
    let paths: Vec<&str> = walked.files.iter().map(|f| f.path.as_str()).collect();
    assert_eq!(
        paths,
        [
            "Sources/SecretStore.swift",
            "secrets/plain.rs",
            "src/CredentialManager.ts",
            "src/secret_store.rs"
        ]
    );
    assert_eq!(walked.skipped.denied, refused.len());
}

#[test]
fn names_above_the_root_do_not_count() {
    let project = Project::new(&["secret-app/src/a.rs", "secret-app/run.sh"]);
    let workspace = project.open("secret-app");
    assert_eq!(slice(&workspace, "src/a.rs"), "OK");
    assert_ne!(slice(&workspace, "run.sh"), "SECRET_DENIED");
    assert_ne!(
        slice(&workspace, project.path("secret-app/run.sh")),
        "SECRET_DENIED"
    );
}

#[test]
fn a_private_directory_cannot_be_the_root() {
    let project = Project::new(&[".ssh/a.rs"]);
    symlink(project.path(".ssh"), project.path("harmless")).unwrap();
    for root in [".ssh", "harmless"] {
        let opened = Workspace::open(Some(&project.path(root)), Policy::default());
        assert_eq!(opened.unwrap_err().code(), "SECRET_DENIED", "{root}");
    }
}

#[test]
fn nothing_outside_the_root_is_reachable() {
    let project = Project::new(&[
        "in/a.rs",
        "out.rs",
        "outside/b.rs",
        ".env",
        "db-secrets.yaml",
    ]);
    symlink(project.path("out.rs"), project.path("in/link.rs")).unwrap();
    symlink(project.path("outside"), project.path("in/dir")).unwrap();
    symlink(project.path(".env"), project.path("in/env.rs")).unwrap();
    symlink(project.path("db-secrets.yaml"), project.path("in/plain.rs")).unwrap();
    symlink(project.path("in/a.rs"), project.path("in/inside.rs")).unwrap();
    let workspace = project.open("in");
    for (path, code) in [
        ("a.rs", "OK"),
        ("inside.rs", "OK"),
        ("./b/../a.rs", "NOT_FOUND"),
        ("../out.rs", "OUTSIDE_ROOT"),
        ("../missing.rs", "OUTSIDE_ROOT"),
        ("../in/../out.rs", "OUTSIDE_ROOT"),
        ("link.rs", "OUTSIDE_ROOT"),
        ("dir/b.rs", "OUTSIDE_ROOT"),
        ("dir", "OUTSIDE_ROOT"),
        ("env.rs", "SECRET_DENIED"),
        ("/etc/hosts", "OUTSIDE_ROOT"),
    ] {
        assert_eq!(slice(&workspace, path), code, "{path}");
    }
    let walked = workspace.outline(&["."], &[]);
    assert_eq!(
        walked.files.len(),
        1,
        "links are not followed: {:?}",
        walked.files
    );
    assert_eq!(walked.skipped.symlinks, 4);
}

#[test]
fn a_refusal_does_not_tell_whether_the_file_exists() {
    let project = Project::new(&[".env", "my-secrets.yaml"]);
    let workspace = project.open(".");
    for name in [".env", ".env.missing", "my-secrets.yaml", "no-secrets.yaml"] {
        assert_eq!(slice(&workspace, name), "SECRET_DENIED", "{name}");
    }
}

#[test]
fn configured_patterns_add_to_the_floor() {
    let project = Project::new(&["internal/keys/a.rs", "a.rs", ".env"]);
    let policy = Policy::default().deny(None, ["Internal/"]).unwrap();
    let workspace = project.open(".").with_policy(policy);
    assert_eq!(slice(&workspace, "a.rs"), "OK");
    assert_eq!(slice(&workspace, "internal/keys/a.rs"), "POLICY_DENIED");
    assert_eq!(
        slice(&workspace, "internal/keys/missing.rs"),
        "POLICY_DENIED"
    );
    assert_eq!(slice(&workspace, ".env"), "SECRET_DENIED");
    let walked = workspace.outline(&["."], &[]);
    assert_eq!((walked.files.len(), walked.skipped.denied), (1, 2));
}

#[test]
fn patterns_with_a_base_hold_below_a_narrower_root() {
    let project = Project::new(&["src/keys/a.rs", "src/b.rs"]);
    let base = fs::canonicalize(project.0.path()).unwrap();
    let policy = Policy::default().deny(Some(&base), ["/src/keys/"]).unwrap();
    let workspace = project.open("src").with_policy(policy);
    assert_eq!(slice(&workspace, "b.rs"), "OK");
    assert_eq!(slice(&workspace, "keys/a.rs"), "POLICY_DENIED");
    assert_eq!(slice(&workspace, "keys/missing.rs"), "POLICY_DENIED");
}

#[test]
fn a_hostile_gitignore_cannot_hang_a_walk() {
    let project = Project::new(&["a.rs", "sub/b.rs"]);
    symlink("/dev/zero", project.path(".gitignore")).unwrap();
    let pipe = project.path("sub/.gitignore");
    assert!(
        std::process::Command::new("mkfifo")
            .arg(pipe)
            .status()
            .unwrap()
            .success()
    );
    assert_eq!(project.open(".").outline(&["."], &[]).files.len(), 2);
}

#[test]
fn large_and_binary_files_are_refused() {
    let project = Project::new(&["a.rs"]);
    project.write("large.rs", &" ".repeat(100));
    project.write("binary.rs", "fn hunter2() {}\0");
    let workspace = project
        .open(".")
        .with_policy(Policy::default().max_file_bytes(50));
    assert_eq!(slice(&workspace, "a.rs"), "OK");
    assert_eq!(slice(&workspace, "large.rs"), "TOO_LARGE");
    assert_eq!(slice(&workspace, "binary.rs"), "BINARY");
    assert_eq!(slice(&workspace, "."), "NOT_A_FILE");
    assert_eq!(workspace.outline(&["."], &[]).skipped.unreadable, 2);
}
