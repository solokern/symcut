//! Runs the real binary in a scratch directory, away from the user's own config.

#![allow(
    dead_code,
    clippy::unwrap_used,
    reason = "shared by several test binaries, which should stop at the first surprise"
)]

use serde_json::Value;
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
};
use tempfile::TempDir;

pub(crate) struct Project {
    dir: TempDir,
}

pub(crate) struct Run {
    pub(crate) code: i32,
    pub(crate) out: String,
    pub(crate) err: String,
}

impl Run {
    pub(crate) fn json(&self) -> Value {
        serde_json::from_str(&self.out).unwrap()
    }
}

impl Project {
    pub(crate) fn new(files: &[(&str, &str)]) -> Self {
        let project = Self {
            dir: tempfile::tempdir().unwrap(),
        };
        fs::create_dir(project.path(".xdg")).unwrap();
        for (file, text) in files {
            project.write(file, text);
        }
        project
    }

    pub(crate) fn path(&self, file: &str) -> PathBuf {
        self.dir.path().join(file)
    }

    pub(crate) fn write(&self, file: &str, text: &str) {
        let path = self.path(file);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    pub(crate) fn user_config(&self, text: &str) {
        self.write(".xdg/symcut/config.toml", text);
    }

    pub(crate) fn run(&self, args: &[&str]) -> Run {
        self.run_in(".", args)
    }

    pub(crate) fn run_in(&self, dir: &str, args: &[&str]) -> Run {
        let output = Command::new(env!("CARGO_BIN_EXE_symcut"))
            .args(args)
            .current_dir(self.path(dir))
            .env("XDG_CONFIG_HOME", self.path(".xdg"))
            .output()
            .unwrap();
        Run {
            code: output.status.code().unwrap(),
            out: String::from_utf8(output.stdout).unwrap(),
            err: String::from_utf8(output.stderr).unwrap(),
        }
    }
}

/// The top of this repository.
pub(crate) fn repository() -> PathBuf {
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR"));
    fs::canonicalize(manifest.join("../..")).unwrap()
}
