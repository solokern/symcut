//! The text output: compact, because every character is paid for by the reader. And what keeps text
//! and JSON from doing anything to a terminal but showing up in it.

use crate::output::{
    ConfigDocument, Document, OutlineDocument, OutlineFile, OutlineSymbol, RefsDocument, Skipped,
    SliceDocument,
};
use serde::Serialize;
use std::fmt::{self, Display, Formatter, Write};
use symcut_core::{LineSpan, alters_display};

/// Text without the characters that would change how a terminal shows the rest of it. Layout stays.
pub(crate) fn printable(text: &str) -> String {
    let is_shown = |c: &char| !alters_display(*c) || matches!(c, '\n' | '\t');
    text.chars().filter(is_shown).collect()
}

/// One line of JSON. The same characters are escaped here, so that a program still gets all of them.
pub(crate) fn json(value: &impl Serialize) -> String {
    let plain = serde_json::to_string(value).unwrap_or_default();
    if !plain.contains(alters_display) {
        return plain;
    }
    let mut line = String::with_capacity(plain.len());
    for c in plain.chars() {
        if alters_display(c) {
            // They are only in strings, and none of them needs more than four digits.
            let _ = write!(line, "\\u{:04x}", u32::from(c));
        } else {
            line.push(c);
        }
    }
    line
}

/// A document as text. Errors are not in it: they go to standard error.
pub(crate) fn text(document: &Document) -> String {
    printable(&Text(document).to_string())
}

struct Text<'a>(&'a Document);

impl Display for Text<'_> {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        match self.0 {
            Document::Outline(document) => outline(f, document),
            Document::Slice(document) => slice(f, document),
            Document::Refs(document) => refs(f, document),
            Document::Config(document) => config(f, document),
            Document::Error(_) => Ok(()),
        }
    }
}

fn outline(f: &mut Formatter<'_>, document: &OutlineDocument) -> fmt::Result {
    for file in &document.files {
        outline_file(f, file)?;
    }
    let omitted = [
        counted(document.omitted_files, "file"),
        counted(document.omitted_symbols, "definition"),
    ];
    let omitted: Vec<String> = omitted.into_iter().flatten().collect();
    if document.stopped_early {
        writeln!(
            f,
            "… at least {} omitted, walk stopped early \
             (try a <subdir>, --files-from -, or raise --budget/--max-lines)",
            omitted.join(" and ")
        )?;
    } else if !omitted.is_empty() {
        writeln!(
            f,
            "… {} omitted (narrow to a subdir, add --depth 1, or raise --budget/--max-lines)",
            omitted.join(" and ")
        )?;
    }
    match skipped(document.skipped) {
        Some(skipped) => writeln!(f, "skipped {skipped}"),
        None => Ok(()),
    }
}

/// `1 file`, `2 files`, or nothing for none.
fn counted(count: usize, what: &str) -> Option<String> {
    let plural = if count == 1 { "" } else { "s" };
    (count > 0).then(|| format!("{count} {what}{plural}"))
}

fn outline_file(f: &mut Formatter<'_>, file: &OutlineFile) -> fmt::Result {
    write!(f, "{} ({} lines, {}", file.path, file.lines, file.language)?;
    if file.partial {
        write!(f, ", partial parse")?;
    }
    if file.omitted > 0 {
        write!(f, ", +{}", file.omitted)?;
    }
    writeln!(f, ")")?;
    file.symbols
        .iter()
        .try_for_each(|symbol| outline_symbol(f, symbol, 1))
}

fn outline_symbol(f: &mut Formatter<'_>, symbol: &OutlineSymbol, level: usize) -> fmt::Result {
    let span = LineSpan {
        start: symbol.start,
        end: symbol.end,
    };
    write!(f, "{:level$}{span} ", "")?;
    for attribute in &symbol.attrs {
        write!(f, "{attribute} ")?;
    }
    f.write_str(&symbol.signature)?;
    if symbol.folded > 0 {
        write!(f, " (+{})", symbol.folded)?;
    }
    writeln!(f)?;
    symbol
        .children
        .iter()
        .try_for_each(|child| outline_symbol(f, child, level + 1))
}

fn slice(f: &mut Formatter<'_>, document: &SliceDocument) -> fmt::Result {
    for found in &document.matches {
        let symbol = &found.location;
        let span = LineSpan {
            start: symbol.start,
            end: symbol.end,
        };
        let shown = LineSpan {
            start: found.code_start,
            end: found.code_end,
        };
        write!(
            f,
            "{}:{span} {} {}",
            document.path, symbol.kind, symbol.name
        )?;
        if shown != span {
            write!(f, " (showing {shown})")?;
        }
        writeln!(f)?;
        writeln!(f, "{}", found.code)?;
    }
    if !document.related.is_empty() {
        let related = document.related.iter().map(|location| {
            let span = LineSpan {
                start: location.start,
                end: location.end,
            };
            format!("{span} {} {}", location.kind, location.name)
        });
        writeln!(f, "also: {}", related.collect::<Vec<_>>().join(", "))?;
    }
    if document.partial {
        writeln!(f, "partial parse: other matches may be missing")?;
    }
    Ok(())
}

fn refs(f: &mut Formatter<'_>, document: &RefsDocument) -> fmt::Result {
    for file in &document.files {
        writeln!(f, "{}", file.path)?;
        for found in &file.refs {
            let kind = match found.kind {
                "definition" => " def",
                "string" => " str",
                "comment" => " com",
                _ => "",
            };
            write!(f, " {}{kind}", found.line)?;
            if !found.within.is_empty() {
                write!(f, " [{}]", found.within)?;
            }
            writeln!(f, " {}", found.text)?;
        }
    }
    if document.omitted > 0 {
        writeln!(
            f,
            "… {} left out (raise --max or set --lang)",
            document.omitted
        )?;
    }
    write!(
        f,
        "{} found, {} files searched",
        document.total, document.scanned
    )?;
    match skipped(document.skipped) {
        Some(skipped) => writeln!(f, ", skipped {skipped}"),
        None => writeln!(f),
    }
}

fn config(f: &mut Formatter<'_>, document: &ConfigDocument) -> fmt::Result {
    let limits = &document.limits;
    let settings = [
        ("max_lines", limits.max_lines),
        ("budget", limits.budget),
        ("depth", limits.depth),
        ("max_refs", limits.max_refs),
        ("max_file_bytes", limits.max_file_bytes),
        ("max_files", limits.max_files),
    ];
    writeln!(f, "[limits]")?;
    for (name, setting) in settings {
        let value = match setting.value {
            usize::MAX => "none".to_owned(),
            value => value.to_string(),
        };
        writeln!(f, "{name} = {value}  # {}", setting.origin)?;
    }
    for (name, patterns) in [("ignore", &document.ignore), ("deny", &document.deny)] {
        for pattern in patterns {
            writeln!(f, "{name} {}  # {}", pattern.pattern, pattern.origin)?;
        }
    }
    for file in &document.files {
        writeln!(f, "read {file}")?;
    }
    let floor = &document.security_floor;
    writeln!(f, "always denied: {}", floor.always_denied.join(" "))?;
    writeln!(f, "except below: {}", floor.except_below.join(" "))?;
    writeln!(
        f,
        "denied unless source code: {}",
        floor.denied_unless_source.join(" ")
    )
}

fn skipped(skipped: Skipped) -> Option<String> {
    let counts = [
        (skipped.denied, "denied"),
        (skipped.symlinks, "symlinks"),
        (skipped.unreadable, "unreadable or too large"),
        (skipped.missing, "missing"),
    ];
    let counts = counts.iter().filter(|(count, _)| *count > 0);
    let mut parts: Vec<String> = counts
        .map(|(count, what)| format!("{count} {what}"))
        .collect();
    if skipped.file_limit_reached {
        parts.push("everything after the file limit".to_owned());
    }
    (!parts.is_empty()).then(|| parts.join(", "))
}
