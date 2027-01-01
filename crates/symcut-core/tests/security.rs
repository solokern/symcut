//! The security floor, seen through the public API.

#![allow(
    clippy::unwrap_used,
    reason = "a test should stop at the first surprise"
)]

mod common;

use common::{LEAK, Project, slice};
use std::{
    fs,
    os::unix::fs::{PermissionsExt, symlink},
};
use symcut_core::{LocalRules, Policy, Workspace};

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
        ".claude/a.rs",
        ".gemini/a.rs",
        ".claude.json",
        ".claude.json.backup",
        ".pgpass",
        ".my.cnf",
        "_netrc",
        ".vault-token",
        ".s3cfg",
        ".boto",
        ".dockercfg",
        "terraform.tfstate",
        "terraform.tfstate.backup",
        "prod.tfvars",
        "prod.auto.tfvars.json",
        "gh/hosts.yml",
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
    symlink(project.path("gone.rs"), project.path("in/broken.rs")).unwrap();
    let workspace = project.open("in");
    for (path, code) in [
        ("a.rs", "OK"),
        ("./b/../a.rs", "NOT_FOUND"),
        ("../out.rs", "OUTSIDE_ROOT"),
        ("../missing.rs", "OUTSIDE_ROOT"),
        ("../in/../out.rs", "OUTSIDE_ROOT"),
        // Wherever a link leads, and whether or not something is there.
        ("link.rs", "SYMLINK_REFUSED"),
        ("inside.rs", "SYMLINK_REFUSED"),
        ("env.rs", "SYMLINK_REFUSED"),
        ("broken.rs", "SYMLINK_REFUSED"),
        ("dir", "SYMLINK_REFUSED"),
        ("dir/b.rs", "SYMLINK_REFUSED"),
        ("dir/missing.rs", "SYMLINK_REFUSED"),
        ("dir/../in/a.rs", "SYMLINK_REFUSED"),
        ("/etc/hosts", "OUTSIDE_ROOT"),
        ("/etc/no-such-file", "OUTSIDE_ROOT"),
        // Existing or not, and whatever the name says about secrets.
        ("../db-secrets.yaml", "OUTSIDE_ROOT"),
        ("../no-secrets.yaml", "OUTSIDE_ROOT"),
    ] {
        assert_eq!(slice(&workspace, path), code, "{path}");
        let outline = workspace.outline(&[path], &[]);
        let refs = workspace.refs_in("hunter2", &[path], &[]).unwrap();
        for errors in [outline.errors, refs.errors] {
            let found = errors.first().map_or("OK", |e| e.code());
            assert_eq!(found, code, "{path}");
        }
    }
    let walked = workspace.outline(&["."], &[]);
    assert_eq!(
        walked.files.len(),
        1,
        "links are not followed: {:?}",
        walked.files
    );
    assert_eq!(walked.skipped.symlinks, 6, "a link to a directory counts");
}

#[test]
fn a_link_is_not_forgotten_on_the_way_back() {
    let project = Project::new(&["in/a.rs", "in/real/b.rs", "in/real/deep/c.rs", "out/d.rs"]);
    symlink("real", project.path("in/link")).unwrap();
    symlink("../out", project.path("in/exit")).unwrap();
    symlink("real/b.rs", project.path("in/b.rs")).unwrap();
    let workspace = project.open("in");
    let round = "real/../".repeat(50);
    let linked = [
        "link/../a.rs",
        "link/../real/b.rs",
        "link/../link/../a.rs",
        "real/../link/../a.rs",
        "real/deep/../../link/../a.rs",
        "link/deep/../../a.rs",
        "exit/../in/a.rs",
        "../in/link/../a.rs",
        "link/../missing.rs",
    ];
    for path in linked {
        for path in [path.to_owned(), format!("{round}{path}")] {
            assert_eq!(slice(&workspace, &path), "SYMLINK_REFUSED", "{path}");
        }
    }
    // Nothing is behind a file, so no link is either. macOS resolves such a path all the same.
    for path in [
        "a.rs/../b.rs",
        "a.rs/../link/b.rs",
        "a.rs/../a.rs",
        "a.rs/b.rs",
    ] {
        assert_eq!(slice(&workspace, path), "NOT_FOUND", "{path}");
    }
    for path in [format!("{round}a.rs"), format!("{round}../in/a.rs")] {
        assert_eq!(slice(&workspace, &path), "OK", "{path}");
    }
}

#[test]
fn another_name_for_the_root_is_not_outside() {
    let project = Project::new(&["in/a.rs", "in/sub/a.rs", "b.rs"]);
    symlink(project.path("in"), project.path("alias")).unwrap();
    symlink(project.path("in/sub"), project.path("side-door")).unwrap();
    symlink(project.path("in"), project.path("in/loop")).unwrap();
    let workspace = project.open("in");
    for (path, code) in [
        ("alias/a.rs", "OK"),
        ("alias/missing.rs", "NOT_FOUND"),
        ("alias/loop/a.rs", "SYMLINK_REFUSED"),
        ("in/loop/a.rs", "SYMLINK_REFUSED"),
        ("side-door/a.rs", "SYMLINK_REFUSED"),
        ("b.rs", "OUTSIDE_ROOT"),
        ("missing.rs", "OUTSIDE_ROOT"),
    ] {
        assert_eq!(slice(&workspace, project.path(path)), code, "{path}");
    }
}

#[test]
fn without_a_root_the_current_directory_is_the_boundary() {
    // Tests run in the directory of their package.
    let workspace = Workspace::open(None, Policy::default()).unwrap();
    for (path, code) in [
        ("src/lib.rs", "SYMBOL_NOT_FOUND"),
        ("../symcut-cli/src/main.rs", "OUTSIDE_ROOT"),
        ("../symcut-cli/src/missing.rs", "OUTSIDE_ROOT"),
        ("../symcut-core/src/lib.rs", "SYMBOL_NOT_FOUND"),
        ("/etc/hosts", "OUTSIDE_ROOT"),
    ] {
        assert_eq!(slice(&workspace, path), code, "{path}");
    }
}

#[test]
fn every_link_in_a_walk_is_counted() {
    let project = Project::new(&["real/a.rs", "in/b.rs", "in/.gitignore", "in/.env"]);
    project.write("in/.gitignore", "ignored\n");
    // A directory without an extension, a file that is not source code, and a broken link.
    symlink(project.path("real"), project.path("in/vendor-src")).unwrap();
    symlink(project.path("real/a.rs"), project.path("in/README.md")).unwrap();
    symlink(project.path("gone"), project.path("in/broken")).unwrap();
    // Not counted: ignored, and hidden.
    symlink(project.path("real"), project.path("in/ignored")).unwrap();
    symlink(project.path("real"), project.path("in/.cache")).unwrap();
    let walked = project.open("in").outline(&["."], &[]);
    assert_eq!((walked.files.len(), walked.skipped.symlinks), (1, 3));
    assert_eq!(walked.skipped.denied, 1);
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

/// One pattern per line, and `?` stands for a file that cannot be understood.
fn deny_file(text: &str) -> Result<LocalRules, String> {
    if text.contains('?') {
        return Err("what?".to_owned());
    }
    Ok(LocalRules {
        deny: text.lines().map(str::to_owned).collect(),
        ..LocalRules::default()
    })
}

#[test]
fn a_directory_brings_its_own_rules() {
    let project = Project::new(&["sub/private.rs", "sub/deep/private.rs", "private.rs"]);
    project.write("sub/.deny", "private.rs\n");
    project.write("sub/deep/open.rs", LEAK);
    let policy = Policy::default().local_rules(".deny", deny_file);
    let workspace = project.open(".").with_policy(policy);
    for (path, code) in [
        ("private.rs", "OK"),
        ("sub/private.rs", "POLICY_DENIED"),
        ("sub/deep/private.rs", "POLICY_DENIED"),
        ("sub/deep/../private.rs", "POLICY_DENIED"),
        ("sub/deep/open.rs", "OK"),
        ("sub/deep/missing.rs", "NOT_FOUND"),
    ] {
        assert_eq!(slice(&workspace, path), code, "{path}");
    }
    for (start, files, denied) in [(".", 2, 2), ("sub", 1, 2), ("sub/deep", 1, 1)] {
        let walked = workspace.outline(&[start], &[]);
        assert!(walked.errors.is_empty(), "{start}: {:?}", walked.errors);
        let found = (walked.files.len(), walked.skipped.denied);
        assert_eq!(found, (files, denied), "{start}");
    }
    assert_eq!(workspace.refs("hunter2", &[]).unwrap().total(), 2);
}

#[test]
fn rules_that_cannot_be_read_are_not_skipped() {
    let project = Project::new(&["bad/a.rs", "linked/a.rs", "a.rs"]);
    project.write("bad/.deny", "?");
    symlink("/dev/zero", project.path("linked/.deny")).unwrap();
    let policy = Policy::default().local_rules(".deny", deny_file);
    let workspace = project.open(".").with_policy(policy);
    for path in ["bad/a.rs", "linked/a.rs"] {
        assert_eq!(slice(&workspace, path), "INVALID_CONFIG", "{path}");
    }
    assert_eq!(slice(&workspace, "a.rs"), "OK");
    let walked = workspace.outline(&["."], &[]);
    assert_eq!(walked.errors[0].code(), "INVALID_CONFIG");
    let refs = workspace.refs("hunter2", &[]).unwrap_err();
    assert_eq!(refs.code(), "INVALID_CONFIG");
}

#[test]
fn rules_behind_a_link_or_a_file_are_not_looked_for() {
    let project = Project::new(&["in/a.rs", "out/x.rs"]);
    project.write("out/.deny", "?");
    symlink("../out", project.path("in/link")).unwrap();
    let policy = Policy::default().local_rules(".deny", deny_file);
    let workspace = project.open("in").with_policy(policy);
    for (path, code) in [
        ("link/x.rs", "SYMLINK_REFUSED"),
        // By name this is `link/x.rs`, but the system stops at what is missing.
        ("missing/../link/x.rs", "NOT_FOUND"),
        ("a.rs/../link/x.rs", "NOT_FOUND"),
        ("a.rs/b/c.rs", "NOT_FOUND"),
    ] {
        assert_eq!(slice(&workspace, path), code, "{path}");
    }
}

#[test]
fn a_directory_that_may_not_be_entered_is_not_taken_for_one_without_rules() {
    let project = Project::new(&["locked/sub/a.rs"]);
    let policy = Policy::default().local_rules(".deny", deny_file);
    let workspace = project.open(".").with_policy(policy);
    let mode = |bits| fs::Permissions::from_mode(bits);
    fs::set_permissions(project.path("locked"), mode(0o000)).unwrap();
    // The superuser may enter everything.
    let is_locked = fs::read_dir(project.path("locked")).is_err();
    let codes = ["locked/a.rs", "locked/sub/a.rs", "locked/sub/no/a.rs"];
    let codes = codes.map(|path| slice(&workspace, path));
    fs::set_permissions(project.path("locked"), mode(0o755)).unwrap();
    if is_locked {
        assert_eq!(codes, ["INVALID_CONFIG"; 3]);
    }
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
