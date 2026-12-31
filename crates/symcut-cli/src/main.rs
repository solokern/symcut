//! The `symcut` command. All the work happens in `symcut-core`; this crate reads arguments and
//! config files, and prints.

#![forbid(unsafe_code)]

mod args;
mod commands;
mod config;
mod fit;
mod output;
mod render;

use args::{Cli, Command};
use clap::Parser;
use commands::{Exit, Reply};
use std::{
    io::{self, Write},
    process::ExitCode,
};

/// Used by the C code of the parsers too: the crate replaces `malloc` as a whole.
#[cfg(target_env = "musl")]
#[global_allocator]
static ALLOCATOR: mimalloc::MiMalloc = mimalloc::MiMalloc;

const AGENT_GUIDE: &str = include_str!("agent-guide.md");

fn main() -> ExitCode {
    let cli = Cli::parse();
    let (reply, json) = match &cli.command {
        Some(Command::Outline(args)) => (commands::outline(args), args.common.json),
        Some(Command::Slice(args)) => (commands::slice(args), args.common.json),
        Some(Command::Refs(args)) => (commands::refs(args), args.common.json),
        Some(Command::Config(args)) => (commands::config(args), args.common.json),
        Some(Command::AgentGuide) => return print(AGENT_GUIDE, Exit::Ok),
        None => return print(&output::schema().unwrap_or_default(), Exit::Ok),
    };
    let Reply {
        document,
        problems,
        exit,
    } = reply.unwrap_or_else(Reply::from);
    let mut errors = io::stderr().lock();
    for problem in &problems {
        // Nothing useful is left to do when standard error is closed.
        let _ = writeln!(errors, "symcut: {}: {}", problem.code, problem.message);
    }
    if json {
        let line = serde_json::to_string(&document).unwrap_or_default() + "\n";
        print(&line, exit)
    } else {
        print(&render::Text(&document).to_string(), exit)
    }
}

/// A reader such as `head` may close the pipe early. That is not an error.
fn print(text: &str, exit: Exit) -> ExitCode {
    let _ = io::stdout().lock().write_all(text.as_bytes());
    ExitCode::from(exit as u8)
}
