//! Lists of paths that another program wrote, such as `git diff --name-only`.

use crate::{Error, Result, Workspace, reader};
use std::{ffi::OsStr, io::Read, os::unix::ffi::OsStrExt, path::Path};

/// What ends each path in a list.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum Separator {
    /// A line break, as in `git diff --name-only`. One carriage return before it is dropped.
    #[default]
    Newline,
    /// A NUL byte, as in `git diff --name-only -z`. The only way to list any file name.
    Nul,
}

/// Paths to look at, as text from somewhere else.
///
/// Nothing in a list is trusted. Each path passes the checks of
/// [`Workspace::resolve`] before it is read, like one that is named directly.
///
/// ```
/// use symcut_core::{PathList, Separator};
///
/// let list = PathList::read(&b"src/a.rs\n\nsrc/b.rs\n"[..], Separator::Newline)?;
/// assert_eq!(list.len(), 2);
/// assert!(PathList::read(std::io::repeat(b'x'), Separator::Newline).is_err());
/// # Ok::<(), symcut_core::Error>(())
/// ```
#[derive(Clone, Debug, Default)]
pub struct PathList {
    bytes: Vec<u8>,
    separator: Separator,
}

impl PathList {
    /// Longer lists are refused: 16 MiB.
    pub const MAX_BYTES: u64 = 16 << 20;

    /// Reads a list to its end, which has to come within [`PathList::MAX_BYTES`].
    ///
    /// # Errors
    ///
    /// [`Error::TooLarge`], [`Error::Unreadable`], or [`Error::InvalidList`] for NUL bytes in a list
    /// of lines, which was meant to be read with [`Separator::Nul`].
    pub fn read(source: impl Read, separator: Separator) -> Result<Self> {
        let bytes = reader::read_stream(source, "the list of paths", Self::MAX_BYTES)?;
        Self::new(bytes, separator)
    }

    fn new(bytes: Vec<u8>, separator: Separator) -> Result<Self> {
        if separator == Separator::Newline && memchr::memchr(0, &bytes).is_some() {
            return Err(Error::InvalidList {
                reason: "it holds NUL bytes, so the paths in it do not end with a line break"
                    .to_owned(),
            });
        }
        Ok(Self { bytes, separator })
    }

    /// The number of paths.
    #[must_use]
    pub fn len(&self) -> usize {
        self.iter().count()
    }

    /// True for a list without a single path.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.iter().next().is_none()
    }

    /// The paths as they are written. Empty ones are left out.
    pub(crate) fn iter(&self) -> impl Iterator<Item = &Path> {
        let separator = self.separator;
        let end = match separator {
            Separator::Newline => b'\n',
            Separator::Nul => 0,
        };
        let entries = self.bytes.split(move |byte| *byte == end);
        let entries = entries.map(move |entry| match separator {
            Separator::Newline => entry.strip_suffix(b"\r").unwrap_or(entry),
            Separator::Nul => entry,
        });
        let paths = entries.filter(|entry| !entry.is_empty());
        paths.map(|entry| Path::new(OsStr::from_bytes(entry)))
    }
}

impl Workspace {
    /// Reads a list from a file. The file passes the same checks as source code, so it has to be
    /// inside the workspace and must not be a secret or a symlink.
    ///
    /// # Errors
    ///
    /// Any error of [`resolve`](Workspace::resolve), of reading the file, and of
    /// [`PathList::read`].
    pub fn path_list(&self, path: impl AsRef<Path>, separator: Separator) -> Result<PathList> {
        let target = self.resolve(path)?;
        let bytes = reader::read(&target.path, &target.shown, PathList::MAX_BYTES)?;
        PathList::new(bytes, separator)
    }
}
