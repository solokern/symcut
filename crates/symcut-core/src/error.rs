//! Errors with stable, machine-readable codes.

use crate::Located;
use std::{fmt::Write, io};

/// A `Result` whose error is [`Error`] unless stated otherwise.
pub type Result<T, E = Error> = std::result::Result<T, E>;

/// Why a request could not be answered.
///
/// Paths are shown the way outlines show them: relative to the workspace when inside it.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum Error {
    /// The path does not exist.
    #[error("{path} does not exist")]
    NotFound {
        /// The path as given.
        path: String,
    },
    /// The file was read but does not define the symbol.
    #[error("no symbol `{symbol}` in {path}{}", hint(similar, *partial))]
    SymbolNotFound {
        /// The name that was asked for.
        symbol: String,
        /// The file that was searched.
        path: String,
        /// Definitions in the file with a similar name, most similar first.
        similar: Vec<Located>,
        /// The grammar met syntax it could not read, so the symbol may still exist.
        partial: bool,
    },
    /// The path matches the built-in secret denylist, which no configuration can relax.
    #[error("{path} is on the built-in secret denylist")]
    SecretDenied {
        /// The path as given.
        path: String,
    },
    /// The path matches a deny pattern added by configuration.
    #[error("{path} is denied by the configured pattern `{pattern}`")]
    PolicyDenied {
        /// The path as given.
        path: String,
        /// The pattern that matched.
        pattern: String,
    },
    /// The path is not below the root.
    #[error("{path} is outside the root")]
    OutsideRoot {
        /// The path as given.
        path: String,
    },
    /// A symlink is on the way from the root to the file, or is the file itself. Where it leads
    /// is not told.
    #[error("{path} goes through a symlink, and those are never followed")]
    SymlinkRefused {
        /// The path as given.
        path: String,
    },
    /// A directory was needed.
    #[error("{path} is not a directory")]
    NotADirectory {
        /// The path as given.
        path: String,
    },
    /// The path is a directory, symlink, pipe, socket or device.
    #[error("{path} is not a regular file")]
    NotAFile {
        /// The path as given.
        path: String,
    },
    /// The file is over the size limit, or grew past it while it was read.
    #[error("{path} is larger than the limit of {limit} bytes")]
    TooLarge {
        /// The path as given.
        path: String,
        /// The limit in force.
        limit: u64,
    },
    /// The file contains NUL bytes.
    #[error("{path} is a binary file")]
    Binary {
        /// The path as given.
        path: String,
    },
    /// The operating system refused the read.
    #[error("cannot read {path}: {source}")]
    Unreadable {
        /// The path as given.
        path: String,
        /// The underlying failure.
        source: io::Error,
    },
    /// The file extension belongs to no supported language.
    #[error("{path} is not in a supported language")]
    UnknownLanguage {
        /// The path or language name as given.
        path: String,
    },
    /// A list of paths cannot be used as it is.
    #[error("bad list of paths: {reason}")]
    InvalidList {
        /// What is wrong with it.
        reason: String,
    },
    /// The text cannot name a symbol.
    #[error("`{symbol}` is not a symbol name")]
    InvalidSymbol {
        /// The text as given.
        symbol: String,
    },
    /// A directory brings its own rules, and they cannot be read. See
    /// [`Policy::local_rules`](crate::Policy::local_rules).
    #[error("{path}: {reason}")]
    InvalidRules {
        /// The file with the rules.
        path: String,
        /// What is wrong with it.
        reason: String,
    },
    /// An ignore or deny pattern is malformed, or tries to re-include paths.
    #[error("bad pattern `{pattern}`: {reason}")]
    InvalidPattern {
        /// The pattern as given.
        pattern: String,
        /// What is wrong with it.
        reason: String,
    },
}

impl Error {
    /// A stable identifier for scripts and agents. Messages may change, codes do not.
    ///
    /// ```
    /// use symcut_core::{Error, Policy, Workspace};
    ///
    /// let refused = Workspace::open(None, Policy::default())?.resolve(".env").unwrap_err();
    /// assert_eq!(refused.code(), "SECRET_DENIED");
    /// # Ok::<(), Error>(())
    /// ```
    #[must_use]
    pub fn code(&self) -> &'static str {
        match self {
            Self::NotFound { .. } => "NOT_FOUND",
            Self::SymbolNotFound { .. } => "SYMBOL_NOT_FOUND",
            Self::SecretDenied { .. } => "SECRET_DENIED",
            Self::PolicyDenied { .. } => "POLICY_DENIED",
            Self::OutsideRoot { .. } => "OUTSIDE_ROOT",
            Self::SymlinkRefused { .. } => "SYMLINK_REFUSED",
            Self::NotADirectory { .. } => "NOT_A_DIRECTORY",
            Self::NotAFile { .. } => "NOT_A_FILE",
            Self::TooLarge { .. } => "TOO_LARGE",
            Self::Binary { .. } => "BINARY",
            Self::Unreadable { .. } => "UNREADABLE",
            Self::UnknownLanguage { .. } => "UNKNOWN_LANGUAGE",
            Self::InvalidList { .. } => "INVALID_LIST",
            Self::InvalidSymbol { .. } => "INVALID_SYMBOL",
            Self::InvalidPattern { .. } => "INVALID_PATTERN",
            Self::InvalidRules { .. } => "INVALID_CONFIG",
        }
    }
}

fn hint(similar: &[Located], partial: bool) -> String {
    let mut hint = String::new();
    if partial {
        hint.push_str(" (some syntax was not understood)");
    }
    for (index, found) in similar.iter().enumerate() {
        let lead = if index == 0 { "; similar:" } else { "," };
        let _ = write!(hint, "{lead} {} ({})", found.name, found.span);
    }
    hint
}
