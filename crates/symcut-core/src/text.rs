//! Fitting source text on one line.

use std::borrow::Cow;

const SIGNATURE_CHARS: usize = 240;

/// One line: whitespace collapsed, control characters dropped.
pub(crate) fn squeeze(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut gap = false;
    for c in text.chars() {
        if c.is_whitespace() || c.is_control() {
            gap = true;
            continue;
        }
        if gap && !out.is_empty() {
            out.push(' ');
        }
        gap = false;
        out.push(c);
    }
    out
}

/// At most `max` characters, with an ellipsis when something was cut.
pub(crate) fn clip(text: &str, max: usize) -> Cow<'_, str> {
    match text
        .char_indices()
        .nth(max)
        .and_then(|(at, _)| text.get(..at))
    {
        None => Cow::Borrowed(text),
        Some(head) => Cow::Owned(format!("{head}…")),
    }
}

/// At most `bytes` bytes from the start of `text`.
pub(crate) fn head_of(text: &str, bytes: usize) -> &str {
    if text.len() <= bytes {
        return text;
    }
    text.get(..floor_boundary(text, bytes)).unwrap_or_default()
}

/// Code on one line, without the gaps and commas that its line breaks leave behind.
pub(crate) fn one_line(raw: &str) -> String {
    let mut line = squeeze(raw);
    let gaps = [
        ("( ", "("),
        (", )", ")"),
        (" )", ")"),
        (", >", ">"),
        (", }", " }"),
        (", ]", "]"),
    ];
    for (from, to) in gaps {
        if line.contains(from) {
            line = line.replace(from, to);
        }
    }
    line
}

/// A declaration on one line, without the token that opened its body.
pub(crate) fn signature(raw: &str) -> String {
    let line = one_line(raw);
    let mut head = line.trim_end();
    for tail in ["{", "=>", "=", ":", ";", ","] {
        head = head.strip_suffix(tail).unwrap_or(head).trim_end();
    }
    clip(head, SIGNATURE_CHARS).into_owned()
}

/// A long line cut to a window that still shows the match at byte `at`.
pub(crate) fn window(line: &str, at: usize, max: usize) -> String {
    if line.trim().chars().count() <= max {
        return squeeze(line);
    }
    let from = floor_boundary(line, at.saturating_sub(max / 3));
    let (before, rest) = line.split_at_checked(from).unwrap_or(("", line));
    let lead = if before.trim().is_empty() { "" } else { "…" };
    format!("{lead}{}", clip(&squeeze(rest), max))
}

/// The last character boundary at or before `at`.
fn floor_boundary(text: &str, at: usize) -> usize {
    let mut back = (0..=at.min(text.len())).rev();
    back.find(|i| text.is_char_boundary(*i)).unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn signatures_fit_on_one_line() {
        let raw = "pub fn a(\n    x: u8,\n    y: u8,\n) -> u8 {";
        assert_eq!(signature(raw), "pub fn a(x: u8, y: u8) -> u8");
        assert_eq!(signature("const f = async (a) =>"), "const f = async (a)");
        assert_eq!(
            signature(&"é".repeat(900)).chars().count(),
            SIGNATURE_CHARS + 1
        );
    }

    #[test]
    fn control_characters_do_not_survive() {
        assert_eq!(squeeze(" a\u{1b}[31m\n  b\r\n"), "a [31m b");
    }

    #[test]
    fn a_window_keeps_the_match_visible() {
        let line = format!("{}needle{}", "é".repeat(500), "x".repeat(500));
        let at = line.find("needle").unwrap();
        let shown = window(&line, at, 90);
        assert!(shown.contains("needle"));
        assert!(shown.chars().count() <= 92);
        assert_eq!(window("  short  ", 2, 90), "short");
    }
}
