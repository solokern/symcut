//! Outlines, symbol slices and reference search for source code, built for AI coding agents.
//!
//! An agent that reads whole files to find one function pays for every line of them. This
//! crate answers the three questions behind such reads:
//!
//! - [`Workspace::outline`]: what is defined here, with signatures and line ranges
//! - [`Workspace::slice`]: the source of one definition
//! - [`Workspace::refs`]: where a name is used, and inside which definition
//!
//! Large repositories do not have to be read as a whole: [`Workspace::outline_until`] stops when the
//! caller has enough, and [`PathList`] takes the files that `git diff` or another program names.
//!
//! Swift, TypeScript, TSX, JavaScript, Rust, Python and Go are parsed with tree-sitter. C, C++,
//! Java, Kotlin, Blood and shell scripts are read by a line scanner.
//!
//! ```
//! use symcut_core::{Language, outline_source};
//!
//! let outline = outline_source(Language::Rust, "pub struct Cart;\nimpl Cart {\n    pub fn total(&self) -> u32 { 0 }\n}\n");
//! let signatures: Vec<_> = outline.symbols.iter().map(|s| s.signature.as_str()).collect();
//! assert_eq!(signatures, ["pub struct Cart", "impl Cart"]);
//! ```
//!
//! # Security
//!
//! Paths often come from a language model, and repositories from strangers. Every path is
//! checked against a [denylist] that no option can relax, confined to the workspace directory
//! without following symlinks, and read through one hardened function, [`read_regular_file`].

#![forbid(unsafe_code)]

#[cfg(not(unix))]
compile_error!("symcut relies on O_NOFOLLOW and supports macOS and Linux only");

/// Compiles the example in the README.
#[cfg(doctest)]
#[doc = include_str!("../README.md")]
struct Readme;

mod error;
mod extract;
mod language;
mod list;
mod names;
mod outline;
mod parallel;
mod policy;
mod reader;
mod refs;
mod select;
mod similar;
mod slice;
mod symbol;
mod text;
mod trail;
mod walk;
mod workspace;

pub use error::{Error, Result};
pub use extract::{SourceOutline, outline_source};
pub use language::Language;
pub use list::{PathList, Separator};
pub use outline::{FileOutline, OutlineReport};
pub use policy::{LocalRules, Policy, denylist};
pub use reader::read_regular_file;
pub use refs::{FileRefs, RefKind, Reference, RefsReport};
pub use slice::{Located, Slice, SliceReport};
pub use symbol::{LineSpan, Symbol, SymbolKind};
pub use text::alters_display;
pub use walk::Skipped;
pub use workspace::{Target, Workspace};
