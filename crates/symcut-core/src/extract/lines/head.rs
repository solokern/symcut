//! Finds where a declaration's signature stops and where its body ends.

use super::{
    Scanner,
    words::{is_word, last_word},
};
use crate::Language;
use std::ops::Range;

/// Words that continue a declaration on the next line.
const CONTINUATIONS: &[&str] = &[
    "where",
    "throws",
    "extends",
    "implements",
    "needs",
    "fails",
    "get()",
    "->",
    "{",
    ":",
    "=",
];
/// Words whose braces belong to the signature, as in `needs { std.sys.Fs }`.
const CLAUSES: &[&str] = &["needs", "fails"];

pub(super) struct Head {
    /// The byte after the signature.
    pub(super) signature_end: usize,
    /// What is between the braces.
    pub(super) body: Option<Range<usize>>,
    /// The byte after the whole declaration.
    pub(super) end: usize,
}

impl Scanner<'_> {
    /// Reads a declaration from `from` on. `is_function` allows a C++ initializer list.
    pub(super) fn head(&mut self, from: usize, limit: usize, is_function: bool) -> Head {
        let is_c_like = matches!(self.language, Language::C | Language::Cpp | Language::Java);
        let mut depth = 0usize;
        // Where a C++ initializer list starts.
        let mut initializers = None;
        let mut at = from;
        while at < limit {
            let Some(byte) = self.byte(at) else { break };
            self.step(1);
            match byte {
                b'(' | b'[' => depth += 1,
                b')' | b']' => depth = depth.saturating_sub(1),
                b'{' if depth > 0
                    || CLAUSES.contains(&self.word_before(at))
                    || (initializers.is_some() && self.follows_name(at)) =>
                {
                    at = self.after_block(at, limit);
                    continue;
                }
                b'{' => {
                    let end = self.after_block(at, limit);
                    let body = at + 1..end.saturating_sub(1).max(at + 1);
                    return Head {
                        signature_end: initializers.unwrap_or(at),
                        body: Some(body),
                        end,
                    };
                }
                _ if depth > 0 => {}
                b';' => {
                    return Head {
                        signature_end: at,
                        body: None,
                        end: at + 1,
                    };
                }
                b'}' => {
                    return Head {
                        signature_end: at,
                        body: None,
                        end: at,
                    };
                }
                b':' if is_function && self.language == Language::Cpp => {
                    let before = at.checked_sub(1).and_then(|i| self.byte(i));
                    if before != Some(b':') && self.byte(at + 1) != Some(b':') {
                        let _ = initializers.get_or_insert(at);
                    }
                }
                b'=' if !self.is_comparison(at) => {
                    let end = self.statement_end(at + 1, limit);
                    return Head {
                        signature_end: at,
                        body: None,
                        end,
                    };
                }
                // C, C++ and Java end declarations with `;` or a body, the others with the line.
                b'\n' if !is_c_like => {
                    let Some(next) = self.next_if(at, limit, CONTINUATIONS) else {
                        return Head {
                            signature_end: at,
                            body: None,
                            end: at,
                        };
                    };
                    at = next;
                    continue;
                }
                _ => {}
            }
            at += 1;
        }
        Head {
            signature_end: limit,
            body: None,
            end: limit,
        }
    }

    /// The byte after a statement that defines nothing.
    pub(super) fn statement_end(&mut self, from: usize, limit: usize) -> usize {
        let mut depth = 0usize;
        let mut at = from;
        while at < limit {
            self.step(1);
            match self.byte(at) {
                Some(b'(' | b'[') => depth += 1,
                Some(b')' | b']') => depth = depth.saturating_sub(1),
                Some(b'{') => {
                    at = self.after_block(at, limit);
                    continue;
                }
                Some(b';') if depth == 0 => return at + 1,
                Some(b'\n') if depth == 0 => match self.next_if(at, limit, &[".", "?."]) {
                    Some(next) => {
                        at = next;
                        continue;
                    }
                    None => return at,
                },
                _ => {}
            }
            at += 1;
        }
        limit
    }

    /// The byte after the brace that closes the one at `open`.
    fn after_block(&mut self, open: usize, limit: usize) -> usize {
        let found = self.pairs.binary_search_by_key(&open, |(o, _)| *o);
        let close = found
            .ok()
            .and_then(|i| self.pairs.get(i))
            .map(|(_, close)| close + 1);
        self.unbalanced |= close.is_none();
        close.unwrap_or(limit).min(limit)
    }

    /// Where the text after the white space at `at` starts, when it starts with an option.
    fn next_if(&self, at: usize, limit: usize, options: &[&str]) -> Option<usize> {
        let rest = self.masked.get(at..limit).unwrap_or_default().trim_start();
        let continues = options.iter().any(|option| rest.starts_with(option));
        continues.then_some(limit - rest.len())
    }

    fn is_comparison(&self, at: usize) -> bool {
        let before = at.checked_sub(1).and_then(|i| self.byte(i));
        matches!(self.byte(at + 1), Some(b'=' | b'>'))
            || matches!(before, Some(b'=' | b'!' | b'<' | b'>'))
    }

    fn word_before(&self, at: usize) -> &str {
        last_word(self.masked.get(..at).unwrap_or_default())
    }

    /// True for `count{1}` in an initializer list, false for the body after `)` or `}`.
    fn follows_name(&self, at: usize) -> bool {
        let before = self.masked.get(..at).unwrap_or_default().trim_end();
        before.ends_with(|c| is_word(c) || c == '>')
    }
}

/// Every brace with the one that closes it, in order of the opening brace.
pub(super) fn brace_pairs(masked: &str) -> Vec<(usize, usize)> {
    let mut open = Vec::new();
    let mut pairs = Vec::new();
    for at in memchr::memchr2_iter(b'{', b'}', masked.as_bytes()) {
        if masked.as_bytes().get(at) == Some(&b'{') {
            open.push(at);
        } else if let Some(start) = open.pop() {
            pairs.push((start, at));
        }
    }
    pairs.sort_unstable();
    pairs
}
