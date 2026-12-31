//! Runs a command and turns the result into a document and an exit code.

use crate::{
    args::{self, Common},
    config::{self, Config, Limits},
    fit::{self, Form, Space},
    output::{
        ConfigDocument, Document, ErrorDocument, Location, OutlineDocument, Problem, RefsDocument,
        RefsFile, RefsLine, SchemaVersion, SecurityFloor, SliceDocument, SliceMatch,
    },
};
use std::num::NonZeroUsize;
use symcut_core::{Error, FileRefs, Located, Policy, Slice, Workspace};

/// How a run ended. Part of the public interface, like the JSON output.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Exit {
    Ok = 0,
    NotFound = 1,
    /// Also used by clap for bad arguments.
    Usage = 2,
    /// Refused by the denylist, the root or a limit, or the config is invalid.
    Refused = 3,
}

impl From<&Error> for Exit {
    fn from(error: &Error) -> Self {
        match error {
            Error::NotFound { .. } | Error::SymbolNotFound { .. } | Error::Unreadable { .. } => {
                Self::NotFound
            }
            Error::SecretDenied { .. }
            | Error::PolicyDenied { .. }
            | Error::OutsideRoot { .. }
            | Error::TooLarge { .. } => Self::Refused,
            _ => Self::Usage,
        }
    }
}

/// What to print and how to exit.
pub(crate) struct Reply {
    pub(crate) document: Document,
    /// For standard error.
    pub(crate) problems: Vec<Problem>,
    pub(crate) exit: Exit,
}

impl Reply {
    fn ok(document: Document) -> Self {
        Self {
            document,
            problems: Vec::new(),
            exit: Exit::Ok,
        }
    }
}

/// Why a command could not answer at all.
pub(crate) struct Failure {
    problem: Problem,
    exit: Exit,
}

impl From<Error> for Failure {
    fn from(error: Error) -> Self {
        Self {
            problem: Problem::from(&error),
            exit: Exit::from(&error),
        }
    }
}

impl From<Failure> for Reply {
    fn from(failure: Failure) -> Self {
        let document = ErrorDocument {
            schema_version: SchemaVersion,
            error: failure.problem.clone(),
        };
        Self {
            document: Document::Error(document),
            problems: vec![failure.problem],
            exit: failure.exit,
        }
    }
}

type Attempt = Result<Reply, Failure>;

fn open(
    common: &Common,
    flags: Limits<Option<NonZeroUsize>>,
) -> Result<(Workspace, Config), Failure> {
    // The root is checked before anything below it is read, config files included.
    let workspace = Workspace::open(common.root.as_deref(), Policy::default())?;
    let config =
        Config::load(workspace.root(), common.preset, flags).map_err(|message| Failure {
            problem: Problem {
                code: "INVALID_CONFIG",
                message,
            },
            exit: Exit::Refused,
        })?;
    let policy = config.policy();
    Ok((workspace.with_policy(policy), config))
}

pub(crate) fn outline(args: &args::Outline) -> Attempt {
    let (workspace, config) = open(&args.common, args.limits())?;
    let report = workspace.outline(&args.paths, &args.lang);
    let mut problems: Vec<Problem> = report.errors.iter().map(Problem::from).collect();
    let mut exit = report
        .errors
        .iter()
        .map(Exit::from)
        .max()
        .unwrap_or(Exit::Ok);
    if report.files.is_empty() && problems.is_empty() {
        let message = "no source files here".to_owned();
        problems.push(Problem {
            code: "NOT_FOUND",
            message,
        });
        exit = Exit::NotFound;
    }
    let limits = config.limits;
    let space = Space {
        lines: limits.max_lines.value,
        tokens: limits.budget.value,
        depth: limits.depth.value,
    };
    let form = if args.common.json {
        Form::Json
    } else {
        Form::Text
    };
    let (files, omitted) = fit::fit(report.files, space, form);
    let document = Document::Outline(OutlineDocument {
        schema_version: SchemaVersion,
        files,
        omitted,
        skipped: report.skipped.into(),
        errors: problems.clone(),
    });
    Ok(Reply {
        document,
        problems,
        exit,
    })
}

pub(crate) fn slice(args: &args::Slice) -> Attempt {
    let (workspace, _) = open(&args.common, Limits::default())?;
    let report = workspace.slice(&args.file, &args.symbol, args.context)?;
    Ok(Reply::ok(Document::Slice(SliceDocument {
        schema_version: SchemaVersion,
        path: report.path,
        language: report.language.name(),
        partial: report.partial,
        matches: report.matches.into_iter().map(slice_match).collect(),
        related: report.related.into_iter().map(location).collect(),
    })))
}

fn slice_match(slice: Slice) -> SliceMatch {
    SliceMatch {
        location: location(slice.symbol),
        signature: slice.signature,
        code_start: slice.shown.start,
        code_end: slice.shown.end,
        code: slice.code,
    }
}

fn location(symbol: Located) -> Location {
    Location {
        kind: symbol.kind.as_str(),
        name: symbol.name,
        start: symbol.span.start,
        end: symbol.span.end,
    }
}

pub(crate) fn refs(args: &args::Refs) -> Attempt {
    let (workspace, config) = open(&args.common, args.limits())?;
    let report = workspace.refs(&args.symbol, &args.lang)?;
    let total = report.total();
    let max = config.limits.max_refs.value;
    let mut left = max;
    let mut files = Vec::new();
    for FileRefs { path, refs, .. } in report.files {
        let refs: Vec<RefsLine> = refs.into_iter().take(left).map(refs_line).collect();
        left -= refs.len();
        if !refs.is_empty() {
            files.push(RefsFile { path, refs });
        }
    }
    let document = Document::Refs(RefsDocument {
        schema_version: SchemaVersion,
        symbol: args.symbol.clone(),
        total,
        omitted: total.saturating_sub(max),
        scanned: report.scanned,
        files,
        skipped: report.skipped.into(),
    });
    let exit = if total == 0 { Exit::NotFound } else { Exit::Ok };
    Ok(Reply {
        document,
        problems: Vec::new(),
        exit,
    })
}

fn refs_line(found: symcut_core::Reference) -> RefsLine {
    RefsLine {
        line: found.line,
        kind: found.kind.as_str(),
        within: found.within,
        text: found.text,
    }
}

pub(crate) fn config(args: &args::Config) -> Attempt {
    let (_, config) = open(&args.common, Limits::default())?;
    let (always_denied, denied_unless_source) = config::security_floor();
    Ok(Reply::ok(Document::Config(ConfigDocument {
        schema_version: SchemaVersion,
        files: config.files,
        limits: config.limits,
        ignore: config.ignore,
        deny: config.deny,
        security_floor: SecurityFloor {
            always_denied,
            denied_unless_source,
        },
    })))
}
