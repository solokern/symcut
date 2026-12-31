//! Keywords per language, and finding names between them.

use super::Scanner;
use crate::{Language, SymbolKind as Kind, text::head_of};
use std::ops::Range;

/// How far the closing bracket of a parameter list or annotation may be. A `<` may as well be
/// a comparison, which has none, and looking for one to the end of the file for each `<` would
/// take forever.
const BRACKET_BYTES: usize = 4 << 10;
const BRACKET_LINES: usize = 64;

/// Words that start a type or function, with what they define.
pub(super) fn keywords(language: Language) -> &'static [(&'static str, Kind)] {
    match language {
        Language::C => &[
            ("struct", Kind::Struct),
            ("union", Kind::Union),
            ("enum", Kind::Enum),
        ],
        Language::Cpp => &[
            ("class", Kind::Class),
            ("struct", Kind::Struct),
            ("union", Kind::Union),
            ("enum", Kind::Enum),
            ("namespace", Kind::Module),
        ],
        Language::Java => &[
            ("class", Kind::Class),
            ("interface", Kind::Interface),
            ("enum", Kind::Enum),
            ("record", Kind::Class),
        ],
        Language::Kotlin => &[
            ("class", Kind::Class),
            ("enum", Kind::Enum),
            ("interface", Kind::Interface),
            ("object", Kind::Class),
            ("fun", Kind::Function),
            ("constructor", Kind::Method),
            ("typealias", Kind::Type),
            ("val", Kind::Property),
            ("var", Kind::Property),
        ],
        Language::Shell => &[("function", Kind::Function)],
        _ => &[
            ("fn", Kind::Function),
            ("struct", Kind::Struct),
            ("enum", Kind::Enum),
            ("union", Kind::Union),
            ("trait", Kind::Trait),
            ("protocol", Kind::Protocol),
            ("interface", Kind::Interface),
            ("impl", Kind::Impl),
            ("extension", Kind::Extension),
            ("type", Kind::Type),
            ("const", Kind::Constant),
        ],
    }
}

/// Words that may come before the keyword or the return type.
#[rustfmt::skip]
const MODIFIERS: &[&str] = &[
    "pub", "priv", "public", "private", "protected", "internal", "export", "static", "async",
    "abstract", "final", "sealed", "open", "override", "inline", "extern", "unsafe", "data",
    "virtual", "explicit", "constexpr", "suspend", "value", "inner", "companion", "synchronized",
    "native", "default", "friend", "lateinit", "operator", "infix", "tailrec",
];

/// Words that can come first in a statement but never in a function declaration.
#[rustfmt::skip]
pub(super) const STATEMENTS: &[&str] = &[
    "if", "else", "for", "while", "do", "switch", "case", "return", "goto", "new", "delete",
    "throw", "try", "catch", "using", "import", "package", "typedef", "assert", "yield", "when",
];

impl Scanner<'_> {
    /// Skips `@Override`, `#[test]`, `[[nodiscard]]` and `template <…>`.
    pub(super) fn after_annotations(&self, start: usize, limit: usize) -> usize {
        let text = self.masked.get(start..limit).unwrap_or_default();
        let mut rest = text.trim_start();
        while let Some(after) = after_annotation(rest) {
            rest = after.trim_start();
        }
        limit - rest.len()
    }

    /// The source of each `@Name(…)` and `#[name(…)]` in a range that holds nothing else.
    pub(super) fn annotations(&self, range: Range<usize>) -> Vec<&str> {
        let mut found = Vec::new();
        let mut rest = self.masked.get(range.clone()).unwrap_or_default();
        rest = rest.trim_start();
        while let Some(after) = after_annotation(rest) {
            if rest.starts_with(['@', '#']) {
                let from = range.end - rest.len();
                found.extend(self.source.get(from..range.end - after.len()));
            }
            rest = after.trim_start();
        }
        found
    }

    /// Skips `pub(crate) static inline`.
    pub(super) fn after_modifiers(&self, start: usize, limit: usize) -> usize {
        let mut rest = self.masked.get(start..limit).unwrap_or_default();
        while let Some(after) = rest.strip_prefix(first_word(rest)) {
            let word = first_word(rest);
            // Elsewhere `const` starts a definition or belongs to the return type.
            let is_const_val = word == "const" && self.language == Language::Kotlin;
            if !MODIFIERS.contains(&word) && !is_const_val {
                break;
            }
            rest = after_brackets(after, '(', ')')
                .unwrap_or(after)
                .trim_start();
        }
        limit - rest.len()
    }

    /// The parenthesis that opens the parameters of a C-style function.
    pub(super) fn parameters_at(&self, start: usize, limit: usize) -> Option<usize> {
        let mut rest = self.masked.get(start..limit)?;
        loop {
            let stop = rest.find(['(', '<', '=', ':', ';', ',', '{', '}']);
            // The next declaration may start on the next line and read all of this again.
            self.step(stop.unwrap_or(rest.len()));
            let stop = stop?;
            let (before, from) = rest.split_at_checked(stop)?;
            if before.trim_end().ends_with("operator") {
                // The symbols after `operator` are its name, also when they are `()`.
                let name = from.strip_prefix("()").unwrap_or(from);
                return name.find('(').map(|i| limit - name.len() + i);
            }
            rest = match from.chars().next()? {
                '(' => return Some(limit - from.len()),
                '<' => after_brackets(from, '<', '>')?,
                ':' => from.strip_prefix("::")?,
                _ => return None,
            };
        }
    }

    pub(super) fn word_at(&self, at: usize) -> &str {
        let rest = self.masked.get(at..).unwrap_or_default();
        rest.split(|c| !is_word(c)).next().unwrap_or_default()
    }
}

pub(super) fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

pub(super) fn first_word(text: &str) -> &str {
    text.trim_start()
        .split(|c| !is_word(c))
        .next()
        .unwrap_or_default()
}

pub(super) fn last_word(text: &str) -> &str {
    text.trim_end()
        .rsplit(|c| !is_word(c))
        .next()
        .unwrap_or_default()
}

/// What follows one annotation, attribute or template head at the start of `text`.
fn after_annotation(text: &str) -> Option<&str> {
    if let Some(name) = text.strip_prefix('@') {
        let name = name.trim_start_matches(|c| is_word(c) || matches!(c, '.' | ':'));
        // Java writes lists in braces: `@Path({"/a", "/b"})`.
        Some(after_closing(name, '(', ')', &[';']).unwrap_or(name))
    } else if text.starts_with("#[") {
        after_brackets(text.trim_start_matches('#'), '[', ']')
    } else if text.starts_with("[[") {
        after_brackets(text, '[', ']')
    } else {
        let parameters = text.strip_prefix("template")?;
        after_brackets(parameters.trim_start(), '<', '>')
    }
}

/// What follows a bracketed text at the start of `text`. A declaration never has `;` or
/// braces in its brackets, so those end the search.
fn after_brackets(text: &str, open: char, close: char) -> Option<&str> {
    after_closing(text, open, close, &[';', '{', '}'])
}

fn after_closing<'t>(text: &'t str, open: char, close: char, stops: &[char]) -> Option<&'t str> {
    let near = head_of(text, BRACKET_BYTES);
    if !near.starts_with(open) || !near.contains(close) {
        return None;
    }
    let mut depth = 0usize;
    let mut lines = 0;
    for (at, c) in near.char_indices() {
        if c == open {
            depth += 1;
        } else if c == close {
            depth = depth.checked_sub(1)?;
            if depth == 0 {
                return text.get(at + close.len_utf8()..);
            }
        } else if stops.contains(&c) {
            return None;
        } else if c == '\n' {
            lines += 1;
            if lines > BRACKET_LINES {
                return None;
            }
        }
    }
    None
}

/// `Shape<T>` in `<T> Shape<T>`.
pub(super) fn after_generics(text: &str) -> &str {
    let text = text.trim_start();
    after_brackets(text, '<', '>').unwrap_or(text)
}

/// The name in ` EXPORT Shape<int> final : Base` or ` outer::inner`.
pub(super) fn c_type_name(words: &str) -> Option<&str> {
    let bytes = words.as_bytes();
    let is_colon = |i: usize| bytes.get(i) == Some(&b':');
    let base = words
        .char_indices()
        .find(|&(i, c)| c == ':' && !is_colon(i + 1) && !i.checked_sub(1).is_some_and(is_colon));
    let head = words
        .get(..base.map_or(words.len(), |(i, _)| i))?
        .trim_end();
    let head = head.strip_suffix(" final").unwrap_or(head);
    let head = head.split('<').next()?.trim_end();
    head.rsplit(char::is_whitespace).next()
}

/// The name after `fun` or `fn`: `slug` in ` <T> List<T>.slug(…)`.
pub(super) fn function_name(words: &str) -> Option<&str> {
    let mut rest = after_generics(words);
    let start = rest;
    loop {
        let stop = rest.find(['(', '<'])?;
        let from = rest.get(stop..)?;
        if from.starts_with('(') {
            let before = start.get(..start.len() - from.len())?;
            // Kotlin tests are often called `like this`.
            if let Some(quoted) = before.trim_end().strip_suffix('`') {
                return quoted.rsplit('`').next();
            }
            let generic = before.trim_end().ends_with('>');
            let name = if generic {
                before.split('<').next()?
            } else {
                before
            };
            return Some(last_word(name));
        }
        rest = after_brackets(from, '<', '>')?;
    }
}

/// Splits `const char *Shape::name` before `Shape`, and `T Grid<T>::at` before `Grid`. An
/// operator keeps its symbols.
pub(super) fn split_function_name(before: &str) -> Option<(&str, &str)> {
    let operator = before.find("operator").filter(|i| {
        let rest = before.get(i + "operator".len()..).unwrap_or_default();
        !rest.starts_with(is_word)
    });
    let mut head = before.get(..operator.unwrap_or(before.len()))?;
    let is_name = |c| is_word(c) || matches!(c, ':' | '~');
    loop {
        let name = head.trim_end_matches(is_name);
        let is_member = before.get(name.len()..)?.starts_with("::");
        if !is_member || !name.ends_with('>') {
            return before.split_at_checked(name.len());
        }
        head = name.get(..open_of_last_bracket(name)?)?;
    }
}

/// Where the `<` of a trailing `<…>` is.
fn open_of_last_bracket(text: &str) -> Option<usize> {
    let mut depth = 0usize;
    for (at, c) in text.char_indices().rev() {
        match c {
            '>' => depth += 1,
            '<' => depth = depth.checked_sub(1)?,
            _ => {}
        }
        if depth == 0 {
            return Some(at);
        }
    }
    None
}
