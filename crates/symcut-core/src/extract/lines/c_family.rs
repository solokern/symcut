//! Declarations that only C, C++ and Java have.

use super::{
    Found, Scanner, Site,
    words::{STATEMENTS, first_word, last_word, split_function_name},
};
use crate::{Language, LineSpan, Symbol, SymbolKind as Kind, text};
use std::collections::HashSet;

impl Scanner<'_> {
    /// The inside of `extern "C" {` or an unnamed namespace, which add no level of their own.
    pub(super) fn transparent_block(&self, site: Site<'_>) -> Option<usize> {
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

    /// `static int parse(char *s) {` and `Shape::area() const {`
    pub(super) fn function(&mut self, site: Site<'_>, at: usize) -> Option<Found> {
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

    /// `typedef struct tag { … } name;` and `typedef int name;`
    pub(super) fn typedef(&mut self, site: Site<'_>, after: usize) -> Option<Found> {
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
    pub(super) fn macro_at(&self, at: usize) -> Option<Symbol> {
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
            attrs: Vec::new(),
            signature: text::signature(&format!("#define {name}{}", parameters.unwrap_or(""))),
            span: LineSpan {
                start,
                end: (start + continued).min(self.line_starts.len()),
            },
            doc_line: self.docs_above(at),
            name_line: start,
            detail: parameters.is_none(),
            stored: false,
            folded: false,
            children: Vec::new(),
        })
    }
}

/// A function that is declared and later defined in the same file is outlined once.
pub(super) fn hide_forward_declarations(found: &mut [Found]) {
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
