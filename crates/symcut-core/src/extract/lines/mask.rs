//! Blanks out comments, literals and preprocessor lines, so that what is left can be read as
//! structure. Offsets do not change: every hidden byte becomes a space.

use crate::Language;
use std::ops::Range;

/// Longest text accepted between two single quotes, as in `'\u{10ffff}'`.
const CHAR_LITERAL_BYTES: usize = 12;

pub(super) struct Masked {
    pub(super) text: String,
    /// The hidden ranges that were comments, in order.
    pub(super) comments: Vec<Range<usize>>,
    /// Where each preprocessor directive starts.
    pub(super) directives: Vec<usize>,
}

pub(super) fn mask(language: Language, source: &str) -> Masked {
    let mut masker = Masker {
        source,
        bytes: source.as_bytes().to_vec(),
        at: 0,
    };
    let mut directives = Vec::new();
    let mut comments = Vec::new();
    while let Some(byte) = masker.peek(0) {
        let start = masker.at;
        let hidden = if language == Language::Shell {
            masker.shell(byte)
        } else {
            masker.c_family(language, byte)
        };
        if hidden {
            masker.blank_from(start);
            match (language, byte) {
                (Language::C | Language::Cpp, b'#') => directives.push(start),
                (_, b'/' | b'#') => comments.push(start..masker.at),
                _ => {}
            }
        } else {
            masker.at += 1;
        }
    }
    let text = String::from_utf8_lossy(&masker.bytes).into_owned();
    Masked {
        text,
        comments,
        directives,
    }
}

struct Masker<'a> {
    source: &'a str,
    bytes: Vec<u8>,
    at: usize,
}

impl Masker<'_> {
    fn peek(&self, ahead: usize) -> Option<u8> {
        self.source.as_bytes().get(self.at + ahead).copied()
    }

    fn previous(&self) -> Option<u8> {
        self.at
            .checked_sub(1)
            .and_then(|i| self.source.as_bytes().get(i))
            .copied()
    }

    fn starts_with(&self, text: &str) -> bool {
        self.source
            .as_bytes()
            .get(self.at..)
            .is_some_and(|rest| rest.starts_with(text.as_bytes()))
    }

    fn blank_from(&mut self, start: usize) {
        let end = self.at.min(self.bytes.len());
        for byte in self.bytes.get_mut(start..end).unwrap_or_default() {
            if *byte != b'\n' {
                *byte = b' ';
            }
        }
    }

    /// Moves to just after the next `end`, or to the end of the text.
    fn skip_past(&mut self, end: &str) {
        let rest = self.source.as_bytes().get(self.at..).unwrap_or_default();
        let found = memchr::memmem::find(rest, end.as_bytes());
        self.at += found.map_or(rest.len(), |i| i + end.len());
    }

    /// Moves to the end of the line, which is the next one after a trailing backslash.
    fn skip_line(&mut self, continues: bool) {
        while let Some(byte) = self.peek(0) {
            match byte {
                b'\n' => return,
                b'\\' if continues => self.at += 2,
                _ => self.at += 1,
            }
        }
    }

    /// Moves past a quoted text that ends on the same line and may hold escapes.
    fn skip_quoted(&mut self, quote: u8) {
        self.at += 1;
        while let Some(byte) = self.peek(0) {
            match byte {
                b'\\' => self.at += 2,
                b'\n' => return,
                _ => self.at += 1,
            }
            if byte == quote {
                return;
            }
        }
    }

    /// True when something was hidden and `at` is just after it.
    fn c_family(&mut self, language: Language, byte: u8) -> bool {
        match byte {
            b'/' if self.starts_with("//") => self.skip_line(false),
            b'/' if self.starts_with("/*") => {
                self.at += 2;
                self.skip_past("*/");
            }
            b'#' if matches!(language, Language::C | Language::Cpp) => self.skip_line(true),
            b'"' if language == Language::Cpp && self.previous() == Some(b'R') => {
                self.skip_raw_string();
            }
            b'"' if self.starts_with("\"\"\"") => {
                self.at += 3;
                self.skip_past("\"\"\"");
            }
            b'"' => self.skip_quoted(b'"'),
            b'\'' => return self.char_literal(),
            _ => return false,
        }
        true
    }

    /// `R"tag( … )tag"`
    fn skip_raw_string(&mut self) {
        self.at += 1;
        let rest = self.source.get(self.at..).unwrap_or_default();
        let tag = rest.split_once('(').map_or("", |(tag, _)| tag);
        let end = format!("){tag}\"");
        self.skip_past(&end);
    }

    /// A lone quote is a digit separator, not the start of a literal.
    fn char_literal(&mut self) -> bool {
        if self.previous().is_some_and(|b| b.is_ascii_digit()) {
            return false;
        }
        let start = self.at;
        self.skip_quoted(b'\'');
        let closed = self.previous() == Some(b'\'') && self.at > start + 1;
        if !closed || self.at - start > CHAR_LITERAL_BYTES {
            self.at = start;
            return false;
        }
        true
    }

    fn shell(&mut self, byte: u8) -> bool {
        match byte {
            b'\\' => self.at += 2,
            b'#' if self.previous().is_none_or(|b| b" \t\n;(".contains(&b)) => {
                self.skip_line(false);
            }
            b'\'' => {
                self.at += 1;
                self.skip_past("'");
            }
            b'"' => self.skip_shell_string(),
            b'<' if self.starts_with("<<") && !self.starts_with("<<<") => return self.heredoc(),
            _ => return false,
        }
        true
    }

    /// Double quotes may hold `$(…)`, which may hold double quotes.
    fn skip_shell_string(&mut self) {
        let mut open = vec![b'"'];
        self.at += 1;
        while let (Some(byte), Some(inside)) = (self.peek(0), open.last().copied()) {
            let in_string = inside == b'"';
            match byte {
                b'\\' => self.at += 1,
                b'"' if in_string => drop(open.pop()),
                b'"' => open.push(b'"'),
                b'$' if in_string && self.peek(1) == Some(b'(') => {
                    self.at += 1;
                    open.push(b'(');
                }
                b'(' if !in_string => open.push(b'('),
                b')' if !in_string => drop(open.pop()),
                b'\'' if !in_string => {
                    self.at += 1;
                    self.skip_past("'");
                    continue;
                }
                _ => {}
            }
            self.at += 1;
        }
    }

    /// Hides the lines between `<<EOF` and `EOF`. The rest of the first line stays.
    fn heredoc(&mut self) -> bool {
        let rest = self.source.get(self.at + 2..).unwrap_or_default();
        let word = rest.trim_start_matches('-').trim_start_matches([' ', '\t']);
        let word = word
            .split(|c: char| c.is_whitespace() || ";|&)<>".contains(c))
            .next();
        let word = word.unwrap_or_default().trim_matches(['\'', '"', '\\']);
        if word.is_empty() || !word.starts_with(|c: char| c.is_alphabetic() || c == '_') {
            return false;
        }
        // Only now: a line of many `<<` that are no here-documents must not be read for each.
        let (line, body) = rest.split_once('\n').unwrap_or((rest, ""));
        self.at += 2 + line.len() + 1;
        for line in body.split_inclusive('\n') {
            self.at += line.len();
            if line.trim_end().trim_start_matches('\t') == word {
                break;
            }
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hidden(language: Language, source: &str) -> String {
        let masked = mask(language, source).text;
        assert_eq!(masked.len(), source.len());
        assert_eq!(masked.lines().count(), source.lines().count());
        masked.split_whitespace().collect::<Vec<_>>().join(" ")
    }

    #[test]
    fn comments_and_literals_disappear() {
        let c = |s| hidden(Language::Cpp, s);
        assert_eq!(c("a // {\nb /* { \n */ c"), "a b c");
        assert_eq!(c(r#"a("}\"{", '{', '\'') b"#), "a( , , ) b");
        assert_eq!(c("n = 1'000'000; {"), "n = 1'000'000; {");
        assert_eq!(c("R\"x( } )\" )x\" b"), "R b");
        assert_eq!(c("#define A(x) { \\\n  {\nint b;"), "int b;");
        assert_eq!(
            hidden(Language::Kotlin, "a \"\"\" { \"x\" \n } \"\"\" b"),
            "a b"
        );
        assert_eq!(c("é = \"é{\";"), "é = ;");
    }

    #[test]
    fn shell_quotes_nest_and_heredocs_disappear() {
        let sh = |s| hidden(Language::Shell, s);
        assert_eq!(sh("a \"$(b \"}\" '{')\" c # }"), "a c");
        assert_eq!(sh("echo ${#list[@]} \\{"), "echo ${#list[@]}");
        assert_eq!(sh("cat <<-'EOF'\n  { it's\n\tEOF\nb"), "cat b");
        assert_eq!(sh("read x <<< \"$y\" z"), "read x <<< z");
        assert_eq!(sh("n=$((1 << 4)) {"), "n=$((1 << 4)) {");
    }

    #[test]
    fn text_that_ends_in_the_middle_is_fine() {
        for source in [
            "\"",
            "'",
            "/*",
            "\\",
            "\"$(",
            "cat <<EOF",
            "R\"",
            "\"\"\"",
            "#",
        ] {
            for language in [Language::Cpp, Language::Shell, Language::Java] {
                let _ = hidden(language, source);
            }
        }
    }
}
