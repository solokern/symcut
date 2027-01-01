//! The only code in symcut that opens a file.

use crate::{Error, Result};
use std::{
    fs::OpenOptions,
    io::{self, Read},
    os::unix::fs::OpenOptionsExt,
    path::Path,
};

/// Reads a regular file of at most `max_bytes`.
///
/// Every check is made on one open file descriptor, so the file cannot be swapped between a
/// check and the read. A symlink is refused rather than followed, a pipe cannot block, and a
/// file that grows while it is read is refused.
///
/// This does not consult the denylist. Use [`Workspace`](crate::Workspace) for paths that come
/// from a user or an agent.
///
/// # Errors
///
/// [`Error::NotFound`], [`Error::NotAFile`], [`Error::TooLarge`] or [`Error::Unreadable`].
pub fn read_regular_file(path: &Path, max_bytes: u64) -> Result<Vec<u8>> {
    read(path, &path.to_string_lossy(), max_bytes)
}

/// Like [`read_regular_file`], but refuses binary files and calls the file `shown` in errors.
pub(crate) fn read_text(path: &Path, shown: &str, max_bytes: u64) -> Result<String> {
    read_text_bytes(path, shown, max_bytes).map(into_text)
}

/// The first half of [`read_text`], for callers who can tell from the bytes that they do not need
/// the text.
pub(crate) fn read_text_bytes(path: &Path, shown: &str, max_bytes: u64) -> Result<Vec<u8>> {
    let bytes = read(path, shown, max_bytes)?;
    if memchr::memchr(0, &bytes).is_some() {
        return Err(Error::Binary {
            path: shown.to_owned(),
        });
    }
    Ok(bytes)
}

/// The second half of [`read_text`]. What is not UTF-8 is replaced.
pub(crate) fn into_text(bytes: Vec<u8>) -> String {
    match String::from_utf8(bytes) {
        Ok(text) => text,
        Err(e) => String::from_utf8_lossy(e.as_bytes()).into_owned(),
    }
}

/// Like [`read_regular_file`], but calls the file `shown` in errors.
pub(crate) fn read(path: &Path, shown: &str, max_bytes: u64) -> Result<Vec<u8>> {
    let shown = || shown.to_owned();
    let unreadable = |source| Error::Unreadable {
        path: shown(),
        source,
    };
    #[expect(
        clippy::disallowed_methods,
        reason = "the one place where files are opened"
    )]
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
        .map_err(|e| match e.raw_os_error() {
            Some(libc::ELOOP) => Error::NotAFile { path: shown() },
            _ if e.kind() == io::ErrorKind::NotFound => Error::NotFound { path: shown() },
            _ => unreadable(e),
        })?;
    let meta = file.metadata().map_err(unreadable)?;
    if !meta.is_file() {
        return Err(Error::NotAFile { path: shown() });
    }
    let too_large = || Error::TooLarge {
        path: shown(),
        limit: max_bytes,
    };
    if meta.len() > max_bytes {
        return Err(too_large());
    }
    let bytes = read_up_to(file, meta.len(), max_bytes).map_err(unreadable)?;
    bytes.ok_or_else(too_large)
}

/// Reads a stream that somebody else opened, such as standard input, and gives up on one that holds
/// more than `max_bytes`. So a pipe without an end costs that much memory and no more.
pub(crate) fn read_stream(source: impl Read, shown: &str, max_bytes: u64) -> Result<Vec<u8>> {
    let bytes = read_up_to(source, 0, max_bytes).map_err(|source| Error::Unreadable {
        path: shown.to_owned(),
        source,
    })?;
    bytes.ok_or_else(|| Error::TooLarge {
        path: shown.to_owned(),
        limit: max_bytes,
    })
}

/// `None` when the source holds more than `max_bytes`, whatever size it claimed to have.
fn read_up_to(source: impl Read, expected: u64, max_bytes: u64) -> io::Result<Option<Vec<u8>>> {
    let mut bytes = Vec::with_capacity(usize::try_from(expected).unwrap_or(0).saturating_add(1));
    let limit = max_bytes.saturating_add(1);
    let read = source.take(limit).read_to_end(&mut bytes)?;
    Ok((u64::try_from(read).unwrap_or(u64::MAX) <= max_bytes).then_some(bytes))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        fs,
        os::unix::fs::symlink,
        process::Command,
        sync::atomic::{AtomicBool, Ordering},
    };

    fn code(path: &Path, max_bytes: u64) -> &'static str {
        read_regular_file(path, max_bytes).unwrap_err().code()
    }

    #[test]
    fn only_regular_files_within_the_limit_are_read() {
        let dir = tempfile::tempdir().unwrap();
        let at = |name: &str| dir.path().join(name);
        fs::write(at("a"), "1234").unwrap();
        assert_eq!(read_regular_file(&at("a"), 4).unwrap(), b"1234");
        assert_eq!(code(&at("a"), 3), "TOO_LARGE");
        symlink(at("a"), at("link")).unwrap();
        assert_eq!(code(&at("link"), 9), "NOT_A_FILE");
        assert_eq!(code(dir.path(), 9), "NOT_A_FILE");
        assert_eq!(code(&at("none"), 9), "NOT_FOUND");
    }

    #[test]
    fn pipes_and_devices_do_not_block() {
        let dir = tempfile::tempdir().unwrap();
        let pipe = dir.path().join("pipe");
        assert!(
            Command::new("mkfifo")
                .arg(&pipe)
                .status()
                .unwrap()
                .success()
        );
        assert_eq!(code(&pipe, 9), "NOT_A_FILE");
        assert_eq!(code(Path::new("/dev/zero"), 9), "NOT_A_FILE");
    }

    #[test]
    fn a_file_that_grows_while_it_is_read_is_refused() {
        // Four bytes when its size was taken, endless when read.
        assert_eq!(read_up_to(io::repeat(b'x'), 4, 9).unwrap(), None);
        assert_eq!(
            read_up_to(&b"12345"[..], 4, 5).unwrap(),
            Some(b"12345".to_vec())
        );
    }

    #[test]
    fn a_file_swapped_for_a_link_never_yields_the_target() {
        let dir = tempfile::tempdir().unwrap();
        let at = |name: &str| dir.path().join(name);
        fs::write(at("private"), "hunter2").unwrap();
        fs::write(at("a"), "plain").unwrap();
        let done = AtomicBool::new(false);
        std::thread::scope(|scope| {
            scope.spawn(|| {
                while !done.load(Ordering::Relaxed) {
                    symlink(at("private"), at("next")).unwrap();
                    fs::rename(at("next"), at("a")).unwrap();
                    fs::write(at("next"), "plain").unwrap();
                    fs::rename(at("next"), at("a")).unwrap();
                }
            });
            let leaked =
                (0..10_000).any(|_| read_regular_file(&at("a"), 99).is_ok_and(|b| b == b"hunter2"));
            done.store(true, Ordering::Relaxed);
            assert!(!leaked);
        });
    }

    #[test]
    fn binary_files_are_refused_and_bad_utf8_is_replaced() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a");
        fs::write(&path, b"a\0b").unwrap();
        assert_eq!(read_text(&path, "a", 9).unwrap_err().code(), "BINARY");
        fs::write(&path, b"a\xffb").unwrap();
        assert_eq!(read_text(&path, "a", 9).unwrap(), "a\u{fffd}b");
    }
}
