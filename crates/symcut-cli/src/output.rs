//! What symcut prints. The JSON output is these types as they are, and the text output is
//! written from them, so both always say the same.

use crate::config::{Limits, Pattern, Setting};
use schemars::{JsonSchema, Schema, SchemaGenerator, generate::SchemaSettings, json_schema};
use serde::{Serialize, Serializer};
use std::borrow::Cow;
use symcut_core::{Error, Located};

/// Raised when a field is removed or changes its meaning. New fields do not raise it.
const SCHEMA_VERSION: u32 = 1;

/// The version of this output format.
#[derive(Debug, Default)]
pub(crate) struct SchemaVersion;

impl Serialize for SchemaVersion {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_u32(SCHEMA_VERSION)
    }
}

impl JsonSchema for SchemaVersion {
    fn inline_schema() -> bool {
        true
    }

    fn schema_name() -> Cow<'static, str> {
        "SchemaVersion".into()
    }

    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({ "const": SCHEMA_VERSION })
    }
}

/// One line of JSON on standard output, told apart by `type`.
#[derive(Debug, JsonSchema, Serialize)]
#[serde(tag = "type", rename_all = "lowercase")]
#[schemars(title = "symcut output, version 1")]
pub(crate) enum Document {
    Outline(OutlineDocument),
    Slice(SliceDocument),
    Refs(RefsDocument),
    Config(ConfigDocument),
    Error(ErrorDocument),
}

/// `symcut outline`
#[derive(Debug, JsonSchema, Serialize)]
pub(crate) struct OutlineDocument {
    pub(crate) schema_version: SchemaVersion,
    pub(crate) files: Vec<OutlineFile>,
    /// The sum of `omitted_files` and `omitted_symbols`.
    pub(crate) omitted: usize,
    /// Files left out to stay within `max_lines` and `budget`. At least this many when
    /// `stopped_early` is set.
    pub(crate) omitted_files: usize,
    /// Top-level definitions left out of the files that are shown, for the same reason. Nested
    /// ones are counted in `folded`.
    pub(crate) omitted_symbols: usize,
    /// The output was full before the last file, so the files after that were not looked for. Absent
    /// when every file was seen.
    #[serde(skip_serializing_if = "is_false")]
    pub(crate) stopped_early: bool,
    /// What to do about `stopped_early`. For people and agents, may change between releases.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) hint: Option<&'static str>,
    pub(crate) skipped: Skipped,
    /// Paths that could not be outlined.
    pub(crate) errors: Vec<Problem>,
}

#[derive(Debug, JsonSchema, Serialize)]
pub(crate) struct OutlineFile {
    pub(crate) path: String,
    pub(crate) language: &'static str,
    /// Lines in the file.
    pub(crate) lines: usize,
    /// Some syntax was not understood, so symbols may be missing.
    pub(crate) partial: bool,
    pub(crate) symbols: Vec<OutlineSymbol>,
    /// Top-level definitions that are not in `symbols`.
    #[serde(skip_serializing_if = "is_zero")]
    pub(crate) omitted: usize,
}

#[derive(Debug, JsonSchema, Serialize)]
pub(crate) struct OutlineSymbol {
    pub(crate) kind: &'static str,
    pub(crate) name: String,
    /// Attributes and decorators, as in `@app.get("/")`. Compiler hints are left out, and long
    /// argument lists are cut after the first argument.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(crate) attrs: Vec<String>,
    pub(crate) signature: String,
    /// The first line, 1-based.
    pub(crate) start: usize,
    /// The last line, inclusive.
    pub(crate) end: usize,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(crate) children: Vec<OutlineSymbol>,
    /// Nested definitions that are not in `children`.
    #[serde(skip_serializing_if = "is_zero")]
    pub(crate) folded: usize,
}

/// `symcut slice`
#[derive(Debug, JsonSchema, Serialize)]
pub(crate) struct SliceDocument {
    pub(crate) schema_version: SchemaVersion,
    pub(crate) path: String,
    pub(crate) language: &'static str,
    /// Some syntax was not understood, so matches may be missing.
    pub(crate) partial: bool,
    pub(crate) matches: Vec<SliceMatch>,
    /// Lesser matches, such as the `impl` blocks of a struct.
    pub(crate) related: Vec<Location>,
}

#[derive(Debug, JsonSchema, Serialize)]
pub(crate) struct SliceMatch {
    #[serde(flatten)]
    pub(crate) location: Location,
    pub(crate) signature: String,
    /// The first line in `code`. Before `start` when a comment documents the definition, or when
    /// context was asked for.
    pub(crate) code_start: usize,
    /// The last line in `code`.
    pub(crate) code_end: usize,
    pub(crate) code: String,
}

#[derive(Clone, Debug, JsonSchema, Serialize)]
pub(crate) struct Location {
    pub(crate) kind: &'static str,
    /// With the enclosing names, as in `Store.open`.
    pub(crate) name: String,
    /// The first line, 1-based.
    pub(crate) start: usize,
    /// The last line, inclusive.
    pub(crate) end: usize,
}

impl From<&Located> for Location {
    fn from(found: &Located) -> Self {
        Self {
            kind: found.kind.as_str(),
            name: found.name.clone(),
            start: found.span.start,
            end: found.span.end,
        }
    }
}

/// `symcut refs`
#[derive(Debug, JsonSchema, Serialize)]
pub(crate) struct RefsDocument {
    pub(crate) schema_version: SchemaVersion,
    pub(crate) symbol: String,
    /// Lines found, including omitted ones.
    pub(crate) total: usize,
    /// Lines left out to stay within `max_refs`.
    pub(crate) omitted: usize,
    /// Files searched.
    pub(crate) scanned: usize,
    /// Files that define the symbol come first.
    pub(crate) files: Vec<RefsFile>,
    pub(crate) skipped: Skipped,
    /// Paths that could not be searched.
    pub(crate) errors: Vec<Problem>,
}

#[derive(Debug, JsonSchema, Serialize)]
pub(crate) struct RefsFile {
    pub(crate) path: String,
    pub(crate) refs: Vec<RefsLine>,
}

#[derive(Debug, JsonSchema, Serialize)]
pub(crate) struct RefsLine {
    /// 1-based.
    pub(crate) line: usize,
    /// `definition`, `reference`, `string` or `comment`.
    pub(crate) kind: &'static str,
    /// The enclosing definitions, as in `Store.open`. Empty at the top level.
    pub(crate) within: String,
    pub(crate) text: String,
}

/// `symcut config --show`
#[derive(Debug, JsonSchema, Serialize)]
pub(crate) struct ConfigDocument {
    pub(crate) schema_version: SchemaVersion,
    /// The files that were read, weakest first.
    pub(crate) files: Vec<String>,
    pub(crate) limits: Limits<Setting>,
    /// Patterns skipped in directory walks.
    pub(crate) ignore: Vec<Pattern>,
    /// Patterns that are refused, on top of the security floor.
    pub(crate) deny: Vec<Pattern>,
    pub(crate) security_floor: SecurityFloor,
}

/// The built-in secret denylist. No setting changes it.
#[derive(Debug, JsonSchema, Serialize)]
pub(crate) struct SecurityFloor {
    /// Refused anywhere in a path.
    pub(crate) always_denied: Vec<String>,
    /// Worktrees of coding agents. The directories around them are refused, and names below them
    /// are judged as anywhere else.
    pub(crate) except_below: Vec<String>,
    /// Refused below the root unless the file is source code.
    pub(crate) denied_unless_source: Vec<String>,
}

/// The command failed as a whole.
#[derive(Debug, JsonSchema, Serialize)]
pub(crate) struct ErrorDocument {
    pub(crate) schema_version: SchemaVersion,
    pub(crate) error: Problem,
}

#[derive(Clone, Debug, JsonSchema, Serialize)]
pub(crate) struct Problem {
    /// Stable, as in `SECRET_DENIED`.
    pub(crate) code: &'static str,
    /// For people. May change between releases.
    pub(crate) message: String,
    /// For `SYMBOL_NOT_FOUND`: definitions with a similar name, most similar first.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(crate) similar: Vec<Location>,
}

impl Problem {
    pub(crate) fn new(code: &'static str, message: String) -> Self {
        Self {
            code,
            message,
            similar: Vec::new(),
        }
    }
}

impl From<&Error> for Problem {
    fn from(error: &Error) -> Self {
        let similar = match error {
            Error::SymbolNotFound { similar, .. } => similar.as_slice(),
            _ => &[],
        };
        Self {
            code: error.code(),
            message: error.to_string(),
            similar: similar.iter().map(Location::from).collect(),
        }
    }
}

/// What directory walks and lists of paths left out.
#[derive(Clone, Copy, Debug, JsonSchema, Serialize)]
pub(crate) struct Skipped {
    /// Refused by the denylist or a deny pattern.
    pub(crate) denied: usize,
    pub(crate) symlinks: usize,
    /// Binary, over the size limit, refused by the operating system, or a directory in a list.
    pub(crate) unreadable: usize,
    /// Paths in the list of `--files-from` where nothing is, such as deleted files. Absent when
    /// there are none.
    #[serde(skip_serializing_if = "is_zero")]
    pub(crate) missing: usize,
    /// The walk or the list stopped at `max_files`.
    pub(crate) file_limit_reached: bool,
}

impl From<symcut_core::Skipped> for Skipped {
    fn from(skipped: symcut_core::Skipped) -> Self {
        Self {
            denied: skipped.denied,
            symlinks: skipped.symlinks,
            unreadable: skipped.unreadable,
            missing: skipped.missing,
            file_limit_reached: skipped.file_limit_reached,
        }
    }
}

/// The JSON Schema of [`Document`], as checked in at `schemas/v1.output.schema.json`.
pub(crate) fn schema() -> serde_json::Result<String> {
    // "For serialize" makes the fields optional that are left out when they are empty.
    let settings = SchemaSettings::draft2020_12().for_serialize();
    let schema = settings.into_generator().into_root_schema_for::<Document>();
    Ok(serde_json::to_string_pretty(&schema)? + "\n")
}

#[expect(
    clippy::trivially_copy_pass_by_ref,
    reason = "serde passes a reference"
)]
fn is_zero(count: &usize) -> bool {
    *count == 0
}

#[expect(
    clippy::trivially_copy_pass_by_ref,
    reason = "serde passes a reference"
)]
fn is_false(flag: &bool) -> bool {
    !*flag
}
