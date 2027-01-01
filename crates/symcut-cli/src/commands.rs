//! Runs a command and turns the result into a document and an exit code.

use crate::{
    args::{self, Common, Listed},
    config::{self, Config, Limits},
    fit::{self, Fitted, Form, Space},
    output::{
        ConfigDocument, Document, ErrorDocument, Location, OutlineDocument, Problem, RefsDocument,
        RefsFile, RefsLine, SchemaVersion, SliceDocument, SliceMatch,
    },
    render,
};
use std::{
    io::{self, IsTerminal},
    num::NonZeroUsize,
    path::Path,
};
use symcut_core::{Error, FileOutline, FileRefs, PathList, Policy, Separator, Slice, Workspace};

/// What to do when an outline was full before the last file.
const NARROW: &str = "outline a subdirectory, or pass --files-from";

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
            | Error::SymlinkRefused { .. }
            | Error::InvalidRules { .. }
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

/// The worst way in which any path failed, or `otherwise`.
fn worst(errors: &[Error], otherwise: Exit) -> Exit {
    errors.iter().map(Exit::from).max().unwrap_or(otherwise)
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
            problem: Problem::new("INVALID_CONFIG", message),
            exit: Exit::Refused,
        })?;
    let policy = config.policy();
    Ok((workspace.with_policy(policy), config))
}

/// The list of `--files-from`, if there is one.
fn list(workspace: &Workspace, listed: &Listed) -> Result<Option<PathList>, Failure> {
    let Some(from) = &listed.files_from else {
        return Ok(None);
    };
    let separator = if listed.null {
        Separator::Nul
    } else {
        Separator::Newline
    };
    if from != Path::new("-") {
        return Ok(Some(workspace.path_list(from, separator)?));
    }
    let input = io::stdin().lock();
    if input.is_terminal() {
        // An agent would wait here for ever.
        return Err(Failure {
            problem: Problem::new("INVALID_LIST", "pipe a list of paths into `-`".to_owned()),
            exit: Exit::Usage,
        });
    }
    Ok(Some(PathList::read(input, separator)?))
}

pub(crate) fn outline(args: &args::Outline) -> Attempt {
    let (workspace, config) = open(&args.common, args.limits())?;
    let list = list(&workspace, &args.listed)?;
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
    let enough = |files: &[FileOutline]| fit::is_full(files, space, form);
    let report = match &list {
        Some(list) => workspace.outline_listed(list, &args.lang, enough),
        None => workspace.outline_until(&args.paths, &args.lang, enough),
    };
    let mut problems: Vec<Problem> = report.errors.iter().map(Problem::from).collect();
    let mut exit = worst(&report.errors, Exit::Ok);
    // A list may well hold no source code, or nothing at all: then nothing of interest changed.
    if report.files.is_empty() && problems.is_empty() && list.is_none() {
        let message = "no source files here".to_owned();
        problems.push(Problem::new("NOT_FOUND", message));
        exit = Exit::NotFound;
    }
    let (stopped_early, skipped) = (report.stopped_early, report.skipped);
    let document = |fitted: Fitted, errors: Vec<Problem>| {
        // At least one more was seen when the walk stopped.
        let omitted_files = fitted.omitted_files + usize::from(stopped_early);
        Document::Outline(OutlineDocument {
            schema_version: SchemaVersion,
            files: fitted.files,
            omitted: omitted_files + fitted.omitted_symbols,
            omitted_files,
            omitted_symbols: fitted.omitted_symbols,
            stopped_early,
            hint: stopped_early.then_some(NARROW),
            skipped: skipped.into(),
            errors,
        })
    };
    // Measured with the largest numbers it can have, so that no field is forgotten. Errors are shown
    // whatever the budget is.
    let nothing_fits = Fitted {
        files: Vec::new(),
        omitted_files: report.files.len(),
        omitted_symbols: report.files.iter().map(|f| f.outline.symbols.len()).sum(),
    };
    let frame = document(nothing_fits, Vec::new());
    let reserved = match form {
        Form::Text => render::text(&frame).len(),
        Form::Json => render::json(&frame).len() + 1,
    };
    let fitted = fit::fit(report.files, space, form, reserved);
    Ok(Reply {
        document: document(fitted, problems.clone()),
        problems,
        exit,
    })
}

pub(crate) fn slice(args: &args::Slice) -> Attempt {
    let (workspace, _) = open(&args.common, Limits::default())?;
    let report = workspace.slice(&args.file, &args.symbol, args.lang, args.context)?;
    Ok(Reply::ok(Document::Slice(SliceDocument {
        schema_version: SchemaVersion,
        path: report.path,
        language: report.language.name(),
        partial: report.partial,
        matches: report.matches.into_iter().map(slice_match).collect(),
        related: report.related.iter().map(Location::from).collect(),
    })))
}

fn slice_match(slice: Slice) -> SliceMatch {
    SliceMatch {
        location: Location::from(&slice.symbol),
        signature: slice.signature,
        code_start: slice.shown.start,
        code_end: slice.shown.end,
        code: slice.code,
    }
}

pub(crate) fn refs(args: &args::Refs) -> Attempt {
    let (workspace, config) = open(&args.common, args.limits())?;
    let list = list(&workspace, &args.listed)?;
    let report = match &list {
        Some(list) => workspace.refs_listed(&args.symbol, list, &args.lang)?,
        None => workspace.refs_in(&args.symbol, &args.paths, &args.lang)?,
    };
    let total = report.total();
    // A list without source code is an answer too: then nothing of interest changed.
    let found = if total > 0 || (list.is_some() && report.scanned == 0) {
        Exit::Ok
    } else {
        Exit::NotFound
    };
    let exit = worst(&report.errors, found);
    let problems: Vec<Problem> = report.errors.iter().map(Problem::from).collect();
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
        errors: problems.clone(),
    });
    Ok(Reply {
        document,
        problems,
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
    Ok(Reply::ok(Document::Config(ConfigDocument {
        schema_version: SchemaVersion,
        files: config.files,
        limits: config.limits,
        ignore: config.ignore,
        deny: config.deny,
        security_floor: config::security_floor(),
    })))
}
