//! Definitions by keyword and brace, for languages without a grammar.
//!
//! Comments and literals are masked first, so nothing inside them looks like a definition, and
//! function bodies are skipped, so statements never do either.

mod c_family;
mod head;
mod mask;
mod words;

use super::{
    MAX_NESTING, attrs,
    leading::{documents, starts_a_line},
};
use crate::{Language, LineSpan, Symbol, SymbolKind as Kind, text};
use c_family::hide_forward_declarations;
use std::{cell::Cell, ops::Range, time::Instant};
use words::{after_generics, c_type_name, first_word, function_name, is_word, keywords, last_word};

/// Steps allowed for each byte of source. Real code takes fewer than ten. Text that looks like
/// the start of a declaration on every line, and never ends one, would take one per byte *and*
/// line. Unlike the deadline, this stops at the same place on every machine.
const STEPS_PER_BYTE: usize = 16;
/// Steps allowed for any source, however short.
const MIN_STEPS: usize = 1 << 16;

/// Symbols in source order, and whether some may be missing: because braces do not match, or
/// because the text took too much work.
pub(super) fn scan(language: Language, source: &str, deadline: Instant) -> (Vec<Symbol>, bool) {
    let masked = mask::mask(language, source);
    let line_starts = memchr::memchr_iter(b'\n', source.as_bytes()).map(|i| i + 1);
    let mut scanner = Scanner {
        language,
        source,
        masked: &masked.text,
        comments: &masked.comments,
        pairs: head::brace_pairs(&masked.text),
        line_starts: std::iter::once(0).chain(line_starts).collect(),
        unbalanced: false,
        steps: Cell::new(0),
        max_steps: source.len().saturating_mul(STEPS_PER_BYTE).max(MIN_STEPS),
        deadline,
        gave_up: false,
    };
    let macros = masked
        .directives
        .iter()
        .filter_map(|at| scanner.macro_at(*at));
    let mut symbols: Vec<Symbol> = macros.collect();
    let file = Site {
        start: 0,
        limit: source.len(),
        parent: None,
        nesting: 0,
    };
    symbols.extend(scanner.block(file));
    symbols.sort_by_key(|s| s.span.start);
    (symbols, scanner.unbalanced || scanner.gave_up)
}

struct Scanner<'a> {
    language: Language,
    source: &'a str,
    /// The source with comments and literals blanked out. Offsets are the same.
    masked: &'a str,
    comments: &'a [Range<usize>],
    pairs: Vec<(usize, usize)>,
    line_starts: Vec<usize>,
    /// Some brace has no partner, so a definition may end too late.
    unbalanced: bool,
    /// Bytes looked at so far, counting those that were looked at again.
    steps: Cell<usize>,
    max_steps: usize,
    deadline: Instant,
    /// The rest was not scanned.
    gave_up: bool,
}

/// The text to look at, and the type or namespace around it.
#[derive(Clone, Copy)]
struct Site<'p> {
    start: usize,
    limit: usize,
    parent: Option<(Kind, &'p str)>,
    nesting: usize,
}

impl Site<'_> {
    fn in_type(&self) -> bool {
        self.parent.is_some_and(|(kind, _)| kind != Kind::Module)
    }
}

/// A declaration and where to go on after it.
struct Found {
    symbol: Symbol,
    end: usize,
    has_body: bool,
}

impl Scanner<'_> {
    fn block(&mut self, site: Site<'_>) -> Vec<Symbol> {
        let mut found: Vec<Found> = Vec::new();
        let mut at = site.start;
        while let Some(start) = self.next_text(at, site.limit) {
            if self.is_exhausted() {
                self.gave_up = true;
                break;
            }
            let here = Site { start, ..site };
            if let Some(inside) = self.transparent_block(here) {
                at = inside;
                continue;
            }
            let head = self.after_annotations(start, site.limit);
            let head = self.after_modifiers(head, site.limit);
            if let Some(next) = self.declaration(here, head) {
                at = next.end.max(start + 1);
                found.push(next);
            } else {
                // Not from `start`: that would read a long row of annotations again and again.
                at = self.statement_end(head, site.limit).max(start + 1);
            }
        }
        if self.language == Language::C {
            hide_forward_declarations(&mut found);
        }
        found.into_iter().map(|f| f.symbol).collect()
    }

    fn step(&self, bytes: usize) {
        self.steps.set(self.steps.get().saturating_add(bytes));
    }

    fn is_exhausted(&self) -> bool {
        self.steps.get() > self.max_steps || Instant::now() > self.deadline
    }

    /// The next byte that could start a declaration.
    fn next_text(&self, from: usize, limit: usize) -> Option<usize> {
        let rest = self.masked.get(from..limit)?;
        let skip = |c: char| c.is_whitespace() || matches!(c, '}' | ')' | ']' | ';' | ',' | ':');
        rest.find(|c| !skip(c)).map(|i| from + i)
    }

    /// `at` is where the declaration goes on after annotations and modifiers.
    fn declaration(&mut self, site: Site<'_>, at: usize) -> Option<Found> {
        let word = self.word_at(at);
        let is_c = matches!(self.language, Language::C | Language::Cpp);
        if is_c && word == "typedef" {
            return self.typedef(site, at + word.len());
        }
        let keyword = keywords(self.language).iter().find(|(k, _)| *k == word);
        if let Some(&(_, kind)) = keyword {
            let found = self.keyword_declaration(site, at + word.len(), kind);
            if found.is_some() {
                return found;
            }
        }
        match self.language {
            Language::C | Language::Cpp | Language::Java => self.function(site, at),
            Language::Shell => self.shell_function(site, at),
            _ => None,
        }
    }

    /// `struct Name …`, `fun name(…)`, `impl Trait for Name …`
    fn keyword_declaration(&mut self, site: Site<'_>, after: usize, kind: Kind) -> Option<Found> {
        let is_function = matches!(kind, Kind::Function | Kind::Method);
        let head = self.head(after, site.limit, is_function);
        let words = self.masked.get(after..head.signature_end)?;
        let name = match (self.language, kind) {
            _ if words.starts_with(is_word) => return None,
            // `struct point origin;` and `struct point *make(void) {` only use a type.
            (Language::C | Language::Cpp, _) => {
                let defines = head.body.is_some() && !words.contains(['(', '=', '*']);
                c_type_name(words).filter(|_| defines)?
            }
            (Language::Shell, _) => words.split(['(', ' ', '\n']).find(|w| !w.is_empty())?,
            (_, Kind::Function) => function_name(words)?,
            (_, Kind::Method) => "constructor",
            (_, Kind::Property) => last_word(words.split([':', '=', '\n']).next()?),
            (_, Kind::Impl) => {
                let target = words
                    .split_once(" for ")
                    .map_or(words, |(_, target)| target);
                first_word(after_generics(target))
            }
            (_, Kind::Enum) => first_word(words.trim_start().trim_start_matches("class ")),
            (_, Kind::Class) if first_word(words).is_empty() => "companion",
            _ => first_word(words),
        };
        if name.is_empty() {
            return None;
        }
        let kind = match kind {
            Kind::Function if site.in_type() => Kind::Method,
            _ => kind,
        };
        let name = name.to_owned();
        let children = match &head.body {
            Some(body) if !is_function && site.nesting < MAX_NESTING => self.block(Site {
                start: body.start,
                limit: body.end,
                parent: Some((kind, &name)),
                nesting: site.nesting + 1,
            }),
            _ => Vec::new(),
        };
        let mut symbol = self.symbol(kind, name, site.start, after, &head);
        symbol.children = children;
        symbol.stored = kind == Kind::Property;
        Some(Found {
            symbol,
            end: head.end,
            has_body: head.body.is_some(),
        })
    }

    /// `deploy-all() {`
    fn shell_function(&mut self, site: Site<'_>, at: usize) -> Option<Found> {
        let line = self.masked.get(at..site.limit)?.lines().next()?;
        let (name, rest) = line.split_once('(')?;
        let name = name.trim_end();
        if name.is_empty() || name.contains(|c: char| c.is_whitespace() || "=$|&;<>{}".contains(c))
        {
            return None;
        }
        let head = self.head(at, site.limit, true);
        if !rest.trim_start().starts_with(')') || head.body.is_none() {
            return None;
        }
        let symbol = self.symbol(Kind::Function, name.to_owned(), site.start, at, &head);
        Some(Found {
            symbol,
            end: head.end,
            has_body: true,
        })
    }

    fn symbol(
        &self,
        kind: Kind,
        name: String,
        start: usize,
        name_from: usize,
        head: &head::Head,
    ) -> Symbol {
        let from = self.after_annotations(start, head.signature_end);
        let name_at = self
            .masked
            .get(name_from..head.signature_end)
            .and_then(|s| s.find(&name));
        let last = head.end.saturating_sub(1).max(start);
        Symbol {
            kind,
            aliases: Vec::new(),
            receiver: None,
            attrs: attrs::compact(self.language, self.annotations(start..from)),
            signature: text::signature(&self.without_comments(from..head.signature_end)),
            span: LineSpan {
                start: self.line_of(start),
                end: self.line_of(last),
            },
            doc_line: self.docs_above(start),
            name_line: self.line_of(name_from + name_at.unwrap_or(0)),
            name,
            detail: false,
            stored: false,
            folded: false,
            children: Vec::new(),
        }
    }

    /// The line where the comment right above a declaration starts.
    fn docs_above(&self, start: usize) -> Option<usize> {
        let mut line = self.line_of(start);
        let mut docs = None;
        let above = self.comments.partition_point(|c| c.end <= start);
        for comment in self.comments.get(..above)?.iter().rev() {
            let touches = self.line_of(comment.end.saturating_sub(1)) + 1 == line;
            if !touches || !starts_a_line(self.source, comment.start) {
                break;
            }
            line = self.line_of(comment.start);
            let text = self.source.get(comment.clone()).unwrap_or_default();
            if documents(self.language, text) {
                docs = Some(line);
            }
        }
        docs
    }

    fn without_comments(&self, range: Range<usize>) -> String {
        let mut text = String::new();
        let mut from = range.start;
        let first = self.comments.partition_point(|c| c.end <= range.start);
        let comments = self.comments.iter().skip(first);
        for comment in comments.take_while(|c| c.start < range.end) {
            text.push_str(self.source.get(from..comment.start).unwrap_or_default());
            text.push(' ');
            from = comment.end;
        }
        text.push_str(self.source.get(from..range.end).unwrap_or_default());
        text
    }

    fn byte(&self, at: usize) -> Option<u8> {
        self.masked.as_bytes().get(at).copied()
    }

    fn line_of(&self, at: usize) -> usize {
        self.line_starts.partition_point(|start| *start <= at)
    }
}
