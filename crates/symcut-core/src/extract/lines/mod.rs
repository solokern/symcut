//! Definitions by keyword and brace, for languages without a grammar.
//!
//! Comments and literals are masked first, so nothing inside them looks like a definition, and
//! function bodies are skipped, so statements never do either.

mod head;
mod mask;
mod words;

use super::MAX_NESTING;
use crate::{Language, LineSpan, Symbol, SymbolKind as Kind, text};
use std::{collections::HashSet, ops::Range};
use words::{
    STATEMENTS, after_generics, c_type_name, first_word, function_name, is_word, keywords,
    last_word, split_function_name,
};

/// Symbols in source order, and whether some braces did not match.
pub(super) fn scan(language: Language, source: &str) -> (Vec<Symbol>, bool) {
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
    (symbols, scanner.unbalanced)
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
            let here = Site { start, ..site };
            if let Some(inside) = self.transparent_block(here) {
                at = inside;
            } else if let Some(next) = self.declaration(here) {
                at = next.end.max(start + 1);
                found.push(next);
            } else {
                at = self.statement_end(start, site.limit).max(start + 1);
            }
        }
        if self.language == Language::C {
            hide_forward_declarations(&mut found);
        }
        found.into_iter().map(|f| f.symbol).collect()
    }

    /// The next byte that could start a declaration.
    fn next_text(&self, from: usize, limit: usize) -> Option<usize> {
        let rest = self.masked.get(from..limit)?;
        let skip = |c: char| c.is_whitespace() || matches!(c, '}' | ')' | ']' | ';' | ',' | ':');
        rest.find(|c| !skip(c)).map(|i| from + i)
    }

    /// The inside of `extern "C" {` or an unnamed namespace, which add no level of their own.
    fn transparent_block(&self, site: Site<'_>) -> Option<usize> {
        if self.language != Language::Cpp && self.language != Language::C {
            return None;
        }
        let rest = self.masked.get(site.start..site.limit)?;
        let head = ["extern", "namespace", "inline namespace"].iter();
        let after = head
            .filter_map(|word| rest.strip_prefix(word))
            .map(str::trim_start);
        after
            .filter(|a| a.starts_with('{'))
            .map(|a| site.limit - a.len() + 1)
            .next()
    }

    fn declaration(&mut self, site: Site<'_>) -> Option<Found> {
        let at = self.after_modifiers(self.after_annotations(site.start, site.limit), site.limit);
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
        symbol.detail = kind == Kind::Property && site.parent.is_some();
        Some(Found {
            symbol,
            end: head.end,
            has_body: head.body.is_some(),
        })
    }

    /// `static int parse(char *s) {` and `Shape::area() const {`
    fn function(&mut self, site: Site<'_>, at: usize) -> Option<Found> {
        let paren = self.parameters_at(at, site.limit)?;
        let before = self.masked.get(at..paren)?.trim_end();
        let (result, qualified) = split_function_name(before)?;
        let (receiver, name) = match qualified.trim_start_matches(':').rsplit_once("::") {
            Some((receiver, name)) => (receiver.split('<').next().map(last_word), name),
            None => (None, qualified),
        };
        let is_name = name.starts_with(|c: char| c.is_alphabetic() || matches!(c, '_' | '~'));
        if !is_name || STATEMENTS.contains(&name) || STATEMENTS.contains(&first_word(result)) {
            return None;
        }
        let is_constructor = receiver.is_some()
            || site
                .parent
                .is_some_and(|(_, parent)| name.trim_start_matches('~') == parent);
        if result.trim().is_empty() && !is_constructor {
            // A macro call such as `MODULE_LICENSE("GPL");`
            return None;
        }
        let head = self.head(paren, site.limit, true);
        let is_method = site.in_type() || receiver.is_some();
        let kind = if is_method {
            Kind::Method
        } else {
            Kind::Function
        };
        let mut symbol = self.symbol(kind, name.to_owned(), site.start, at + result.len(), &head);
        symbol.receiver = receiver.map(str::to_owned);
        Some(Found {
            symbol,
            end: head.end,
            has_body: head.body.is_some(),
        })
    }

    /// `deploy-all() {`
    fn shell_function(&mut self, site: Site<'_>, at: usize) -> Option<Found> {
        let (name, rest) = self.masked.get(at..site.limit)?.split_once('(')?;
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

    /// `typedef struct tag { … } name;` and `typedef int name;`
    fn typedef(&mut self, site: Site<'_>, after: usize) -> Option<Found> {
        let head = self.head(after, site.limit, false);
        let words = self.masked.get(after..head.signature_end)?;
        let kind = match first_word(words) {
            "struct" => Kind::Struct,
            "union" => Kind::Union,
            "enum" => Kind::Enum,
            _ => Kind::Type,
        };
        if head.body.is_none() {
            // `typedef int (*callback)(void);`
            let pointer = words.split_once("(*").map(|(_, rest)| first_word(rest));
            let plain = words.split('[').next().map(last_word);
            let name = pointer.or(plain).filter(|n| !n.is_empty())?.to_owned();
            let symbol = self.symbol(Kind::Type, name, site.start, after, &head);
            return Some(Found {
                symbol,
                end: head.end,
                has_body: false,
            });
        }
        let end = self.statement_end(head.end, site.limit);
        let name =
            last_word(self.masked.get(head.end..end)?.trim_end_matches([';', ' '])).to_owned();
        let tag = words
            .split_whitespace()
            .nth(1)
            .unwrap_or_default()
            .to_owned();
        let mut symbol = self.symbol(kind, name, site.start, after, &head);
        symbol.signature = format!("{} {}", symbol.signature, symbol.name);
        symbol.span.end = self.line_of(end.saturating_sub(1));
        symbol.name_line = symbol.span.end;
        symbol.aliases = if tag.is_empty() || tag == symbol.name {
            Vec::new()
        } else {
            vec![tag]
        };
        Some(Found {
            symbol,
            end,
            has_body: true,
        })
    }

    /// `#define SQUARE(x) …`. Plain constants are detail, include guards are left out.
    fn macro_at(&self, at: usize) -> Option<Symbol> {
        let line = self.source.get(at..)?.lines().next()?;
        let definition = line
            .strip_prefix('#')?
            .trim_start()
            .strip_prefix("define ")?
            .trim_start();
        let name = first_word(definition);
        let after = definition.get(name.len()..)?;
        if name.is_empty() || after.trim().is_empty() {
            return None;
        }
        let parameters = after
            .split_inclusive(')')
            .next()
            .filter(|p| p.starts_with('('));
        let start = self.line_of(at);
        let rest = self.source.get(at..)?.lines();
        let continued = rest.take_while(|l| l.trim_end().ends_with('\\')).count();
        Some(Symbol {
            kind: if parameters.is_some() {
                Kind::Macro
            } else {
                Kind::Constant
            },
            name: name.to_owned(),
            aliases: Vec::new(),
            receiver: None,
            signature: text::signature(&format!("#define {name}{}", parameters.unwrap_or(""))),
            span: LineSpan {
                start,
                end: (start + continued).min(self.line_starts.len()),
            },
            name_line: start,
            detail: parameters.is_none(),
            folded: false,
            children: Vec::new(),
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
            signature: text::signature(&self.without_comments(from..head.signature_end)),
            span: LineSpan {
                start: self.line_of(start),
                end: self.line_of(last),
            },
            name_line: self.line_of(name_from + name_at.unwrap_or(0)),
            name,
            detail: false,
            folded: false,
            children: Vec::new(),
        }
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

/// A function that is declared and later defined in the same file is outlined once.
fn hide_forward_declarations(found: &mut [Found]) {
    let defined = found
        .iter()
        .filter(|f| f.has_body)
        .map(|f| f.symbol.name.clone());
    let defined: HashSet<String> = defined.collect();
    for forward in found.iter_mut().filter(|f| !f.has_body) {
        let is_function = forward.symbol.kind == Kind::Function;
        forward.symbol.detail |= is_function && defined.contains(&forward.symbol.name);
    }
}
