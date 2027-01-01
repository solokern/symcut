//! The command line.

use crate::config::{Limits, MIN_BUDGET, Preset};
use clap::{Args, Parser, Subcommand};
use std::{num::NonZeroUsize, path::PathBuf};
use symcut_core::Language;

/// Outlines code, cuts out symbols and finds references, so that nobody has to read whole files.
#[derive(Debug, Parser)]
#[command(
    name = "symcut",
    version,
    arg_required_else_help = true,
    args_conflicts_with_subcommands = true,
    after_help = "Exit codes: 0 ok, 1 not found, 2 bad usage, 3 refused by policy or bad config.\n\
                  Secrets such as .env, keys and credentials are always refused."
)]
pub(crate) struct Cli {
    /// Print the JSON Schema of --json output
    #[arg(long)]
    pub(crate) schema: bool,

    #[command(subcommand)]
    pub(crate) command: Option<Command>,
}

#[derive(Debug, Subcommand)]
pub(crate) enum Command {
    /// List what files and directories define: signatures and line ranges, no bodies
    Outline(Outline),
    /// Print the source of one definition
    Slice(Slice),
    /// Find where a name is used, and inside which definition
    Refs(Refs),
    /// Show the settings in force and where they come from
    Config(Config),
    /// Print instructions to paste into AGENTS.md, CLAUDE.md or .cursorrules
    AgentGuide,
}

#[derive(Args, Debug)]
pub(crate) struct Common {
    /// Start paths here and refuse everything outside [default: current directory]
    #[arg(long, value_name = "DIR")]
    pub(crate) root: Option<PathBuf>,

    /// Apply a set of limits and patterns
    #[arg(long, value_enum)]
    pub(crate) preset: Option<Preset>,

    /// Print versioned JSON (see --schema)
    #[arg(long)]
    pub(crate) json: bool,
}

/// Paths that another program wrote.
#[derive(Args, Debug)]
pub(crate) struct Listed {
    /// Take the files from this list, one path per line, or from standard input with `-`
    #[arg(long, value_name = "LIST", conflicts_with = "paths")]
    pub(crate) files_from: Option<PathBuf>,

    /// The paths in the list end with a NUL byte, as written by `git diff -z`
    // Not only `requires`: clap drops that when `paths` rules the list out.
    #[arg(short = '0', long, requires = "files_from", conflicts_with = "paths")]
    pub(crate) null: bool,
}

#[derive(Args, Debug)]
#[command(
    override_usage = "symcut outline [OPTIONS] <PATH>...\n       \
                      symcut outline [OPTIONS] --files-from <LIST>",
    after_help = "Stops as soon as the output is full, and says so. What changed on a branch:\n  \
                  git diff --name-only -z main...HEAD | symcut outline --files-from - -0"
)]
pub(crate) struct Outline {
    /// Files or directories
    #[arg(required_unless_present = "files_from", value_name = "PATH")]
    pub(crate) paths: Vec<PathBuf>,

    #[command(flatten)]
    pub(crate) listed: Listed,

    /// Show at most this many levels of nesting
    #[arg(long, value_name = "N")]
    pub(crate) depth: Option<NonZeroUsize>,

    /// Print at most this many lines [default: 400]
    #[arg(long, value_name = "N")]
    pub(crate) max_lines: Option<NonZeroUsize>,

    /// Print at most about this many tokens, folding deep levels first
    #[arg(long, value_name = "TOKENS", value_parser = parse_budget)]
    pub(crate) budget: Option<NonZeroUsize>,

    /// Only these languages, comma separated. Also names the language of an unknown extension
    #[arg(long, value_name = "LANG", value_delimiter = ',', value_parser = parse_language)]
    pub(crate) lang: Vec<Language>,

    #[command(flatten)]
    pub(crate) common: Common,
}

#[derive(Args, Debug)]
pub(crate) struct Slice {
    /// The file that defines the symbol
    pub(crate) file: PathBuf,

    /// The name, which may be qualified: `Store.open` or `Store::open`
    pub(crate) symbol: String,

    /// The language of a file whose extension says nothing
    #[arg(long, value_name = "LANG", value_parser = parse_language)]
    pub(crate) lang: Option<Language>,

    /// Add this many lines before and after
    #[arg(long, value_name = "N", default_value_t = 0)]
    pub(crate) context: usize,

    #[command(flatten)]
    pub(crate) common: Common,
}

#[derive(Args, Debug)]
#[command(
    override_usage = "symcut refs [OPTIONS] <SYMBOL> [PATH]...\n       \
                      symcut refs [OPTIONS] <SYMBOL> --files-from <LIST>",
    after_help = "Uses in what changed on a branch:\n  \
                  git diff --name-only -z main...HEAD | symcut refs load --files-from - -0"
)]
pub(crate) struct Refs {
    /// The name, matched as a whole word
    pub(crate) symbol: String,

    /// Files or directories to search
    #[arg(value_name = "PATH", default_value = ".")]
    pub(crate) paths: Vec<PathBuf>,

    #[command(flatten)]
    pub(crate) listed: Listed,

    /// Only these languages, comma separated. Also names the language of an unknown extension
    #[arg(long, value_name = "LANG", value_delimiter = ',', value_parser = parse_language)]
    pub(crate) lang: Vec<Language>,

    /// Print at most this many references [default: 50]
    #[arg(long, value_name = "N")]
    pub(crate) max: Option<NonZeroUsize>,

    #[command(flatten)]
    pub(crate) common: Common,
}

#[derive(Args, Debug)]
pub(crate) struct Config {
    /// Print the effective settings
    #[arg(long, required = true)]
    pub(crate) show: bool,

    #[command(flatten)]
    pub(crate) common: Common,
}

impl Outline {
    pub(crate) fn limits(&self) -> Limits<Option<NonZeroUsize>> {
        Limits {
            depth: self.depth,
            max_lines: self.max_lines,
            budget: self.budget,
            ..Limits::default()
        }
    }
}

impl Refs {
    pub(crate) fn limits(&self) -> Limits<Option<NonZeroUsize>> {
        Limits {
            max_refs: self.max,
            ..Limits::default()
        }
    }
}

fn parse_language(name: &str) -> Result<Language, String> {
    name.parse().map_err(|_| {
        let known: Vec<_> = Language::ALL.iter().map(|l| l.name()).collect();
        format!("use one of {}", known.join(", "))
    })
}

fn parse_budget(tokens: &str) -> Result<NonZeroUsize, String> {
    let parsed = tokens
        .parse()
        .ok()
        .filter(|n: &NonZeroUsize| n.get() >= MIN_BUDGET);
    parsed.ok_or_else(|| format!("needs a whole number of {MIN_BUDGET} or more"))
}
