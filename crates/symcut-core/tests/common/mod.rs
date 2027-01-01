//! A scratch project full of files that would give themselves away.

#![allow(
    dead_code,
    clippy::unwrap_used,
    reason = "shared by several test binaries, which should stop at the first surprise"
)]

use std::{
    fs,
    path::{Path, PathBuf},
};
use symcut_core::{Policy, Workspace};
use tempfile::TempDir;

pub(crate) const LEAK: &str = "fn hunter2() {}\n";

pub(crate) struct Project(pub(crate) TempDir);

impl Project {
    pub(crate) fn new(files: &[&str]) -> Self {
        let project = Self(tempfile::tempdir().unwrap());
        for file in files {
            project.write(file, LEAK);
        }
        project
    }

    pub(crate) fn write(&self, file: &str, text: &str) {
        let path = self.path(file);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    pub(crate) fn path(&self, file: &str) -> PathBuf {
        self.0.path().join(file)
    }

    pub(crate) fn open(&self, root: &str) -> Workspace {
        Workspace::open(Some(&self.path(root)), Policy::default()).unwrap()
    }
}

/// The error code of a slice, or `OK`.
pub(crate) fn slice(workspace: &Workspace, path: impl AsRef<Path>) -> &'static str {
    workspace
        .slice(path, "hunter2", None, 0)
        .map_or_else(|e| e.code(), |_| "OK")
}
