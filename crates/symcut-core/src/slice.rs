//! `slice`: the source of one definition.

use crate::{
    Error, Language, LineSpan, Result, Symbol, SymbolKind, Workspace, extract, similar::similar,
};
use std::path::Path;
use tree_sitter::Parser;

/// The definitions of a symbol in one file.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct SliceReport {
    /// Relative to the workspace when inside it.
    pub path: String,
    /// The language it was read as.
    pub language: Language,
    /// Usually one. Overloads and conditional definitions give more.
    pub matches: Vec<Slice>,
    /// Lesser matches, such as the `impl` blocks of a struct, without their source.
    pub related: Vec<Located>,
    /// Some syntax was not understood, so matches may be missing.
    pub partial: bool,
}

/// A definition and where it is.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Located {
    /// What it is.
    pub kind: SymbolKind,
    /// The name with the enclosing ones, as in `Store.open`.
    pub name: String,
    /// The lines it covers.
    pub span: LineSpan,
}

/// The source of a definition.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct Slice {
    /// Which definition this is.
    pub symbol: Located,
    /// The declaration on one line.
    pub signature: String,
    /// The lines in `code`: the definition, the comment that documents it, and the context that
    /// was asked for.
    pub shown: LineSpan,
    /// The source, exactly as in the file.
    pub code: String,
}

impl Workspace {
    /// Cuts the definition of `symbol` out of a file, with the documentation right above it and
    /// `context` extra lines on each side.
    ///
    /// The name may be qualified, as in `Store.open` or `Store::open`. `language` tells how to
    /// read a file whose extension says nothing.
    ///
    /// # Errors
    ///
    /// [`Error::SymbolNotFound`] with similar names, or any error of
    /// [`resolve`](Workspace::resolve) and of reading the file.
    pub fn slice(
        &self,
        path: impl AsRef<Path>,
        symbol: &str,
        language: Option<Language>,
        context: usize,
    ) -> Result<SliceReport> {
        let parts: Vec<&str> = symbol
            .split(['.', ':', '#'])
            .filter(|p| !p.is_empty())
            .collect();
        let Some((name, qualifiers)) = parts.split_last() else {
            return Err(Error::InvalidSymbol {
                symbol: symbol.to_owned(),
            });
        };
        let target = self.resolve(path)?;
        if target.is_dir {
            return Err(Error::NotAFile { path: target.shown });
        }
        let Some(language) = target.language().or(language) else {
            return Err(Error::UnknownLanguage { path: target.shown });
        };
        let source = self.read(&target)?;
        let outline = extract::parse(&mut Parser::new(), language, &source).0;

        let all = flatten(&outline.symbols);
        let wanted = |c: &&Candidate<'_>| {
            c.symbol.answers_to(symbol)
                || (c.symbol.answers_to(name) && c.enclosing().ends_with(qualifiers))
        };
        let hits: Vec<&Candidate<'_>> = all.iter().filter(wanted).collect();
        if hits.is_empty() {
            return Err(Error::SymbolNotFound {
                symbol: symbol.to_owned(),
                path: target.shown,
                similar: similar(&all, name, qualifiers),
                partial: outline.partial,
            });
        }
        let (best, related) = rank(hits);
        let lines: Vec<&str> = source.lines().collect();
        Ok(SliceReport {
            path: target.shown,
            language,
            matches: best.into_iter().map(|c| c.cut(&lines, context)).collect(),
            related: related.into_iter().map(Candidate::locate).collect(),
            partial: outline.partial,
        })
    }
}

pub(crate) struct Candidate<'a> {
    pub(crate) symbol: &'a Symbol,
    /// Enclosing names, outermost first, then its own.
    path: Vec<&'a str>,
}

impl Candidate<'_> {
    pub(crate) fn enclosing(&self) -> Vec<&str> {
        let above = self.path.split_last().map_or(&[][..], |(_, above)| above);
        above
            .iter()
            .flat_map(|name| name.split(['.', ':']))
            .filter(|n| !n.is_empty())
            .collect()
    }

    pub(crate) fn locate(&self) -> Located {
        Located {
            kind: self.symbol.kind,
            name: self.path.join("."),
            span: self.symbol.span,
        }
    }

    fn cut(&self, lines: &[&str], context: usize) -> Slice {
        let span = self.symbol.span;
        let start = self.symbol.doc_line.unwrap_or(span.start);
        let shown = LineSpan {
            start: start.saturating_sub(context).max(1),
            end: span.end.saturating_add(context).min(lines.len()),
        };
        let code = lines
            .get(shown.start - 1..shown.end)
            .unwrap_or_default()
            .join("\n");
        Slice {
            symbol: self.locate(),
            signature: self.symbol.signature.clone(),
            shown,
            code,
        }
    }

    /// A definition beats a hidden detail, which beats a block that only extends the type.
    fn rank(&self) -> u8 {
        match (self.symbol.kind.extends_type(), self.symbol.detail) {
            (false, false) => 0,
            (false, true) => 1,
            _ => 2,
        }
    }
}

fn flatten(symbols: &[Symbol]) -> Vec<Candidate<'_>> {
    let mut all = Vec::new();
    let mut pending: Vec<(&Symbol, Vec<&str>)> = Vec::new();
    pending.extend(symbols.iter().rev().map(|s| (s, Vec::new())));
    while let Some((symbol, mut path)) = pending.pop() {
        path.extend(symbol.receiver.as_deref());
        path.push(&symbol.name);
        pending.extend(
            symbol
                .children
                .iter()
                .rev()
                .map(|child| (child, path.clone())),
        );
        all.push(Candidate { symbol, path });
    }
    all
}

/// Splits matches into those to cut and those to mention, both in source order.
fn rank<'a, 'b>(hits: Vec<&'b Candidate<'a>>) -> (Vec<&'b Candidate<'a>>, Vec<&'b Candidate<'a>>) {
    let best = hits.iter().map(|c| c.rank()).min().unwrap_or(0);
    let (mut cut, related): (Vec<_>, Vec<_>) = hits.into_iter().partition(|c| c.rank() == best);
    // A match inside another match is already in its source.
    let spans: Vec<LineSpan> = cut.iter().map(|c| c.symbol.span).collect();
    cut.retain(|c| !spans.iter().any(|span| span.encloses(c.symbol.span)));
    (cut, related)
}
