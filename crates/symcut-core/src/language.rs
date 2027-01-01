//! Supported languages and how files map to them.

use crate::{Error, text};
use std::{fmt, path::Path, str::FromStr};

/// A language that symcut can outline.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
#[expect(missing_docs, reason = "the variants are language names")]
pub enum Language {
    Swift,
    TypeScript,
    Tsx,
    JavaScript,
    Rust,
    Python,
    Go,
    C,
    Cpp,
    Java,
    Kotlin,
    Blood,
    Shell,
}

impl Language {
    /// Every supported language.
    pub const ALL: &'static [Self] = &[
        Self::Swift,
        Self::TypeScript,
        Self::Tsx,
        Self::JavaScript,
        Self::Rust,
        Self::Python,
        Self::Go,
        Self::C,
        Self::Cpp,
        Self::Java,
        Self::Kotlin,
        Self::Blood,
        Self::Shell,
    ];

    /// The language of a file, judged by its extension in any letter case.
    ///
    /// ```
    /// use std::path::Path;
    /// use symcut_core::Language;
    ///
    /// assert_eq!(Language::from_path(Path::new("App.TSX")), Some(Language::Tsx));
    /// assert_eq!(Language::from_path(Path::new("notes.md")), None);
    /// ```
    #[must_use]
    pub fn from_path(path: &Path) -> Option<Self> {
        let extension = path.extension()?.to_str()?.to_ascii_lowercase();
        Self::with_extension(&extension)
    }

    fn with_extension(extension: &str) -> Option<Self> {
        let mut all = Self::ALL.iter();
        all.find(|l| l.extensions().contains(&extension)).copied()
    }

    /// The lowercase name used in output and accepted by [`FromStr`].
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Swift => "swift",
            Self::TypeScript => "typescript",
            Self::Tsx => "tsx",
            Self::JavaScript => "javascript",
            Self::Rust => "rust",
            Self::Python => "python",
            Self::Go => "go",
            Self::C => "c",
            Self::Cpp => "cpp",
            Self::Java => "java",
            Self::Kotlin => "kotlin",
            Self::Blood => "blood",
            Self::Shell => "shell",
        }
    }

    /// File extensions, in lowercase and without the dot.
    #[must_use]
    pub fn extensions(self) -> &'static [&'static str] {
        match self {
            Self::Swift => &["swift"],
            Self::TypeScript => &["ts", "mts", "cts"],
            Self::Tsx => &["tsx"],
            Self::JavaScript => &["js", "jsx", "mjs", "cjs"],
            Self::Rust => &["rs"],
            Self::Python => &["py", "pyi"],
            Self::Go => &["go"],
            Self::C => &["c", "h"],
            Self::Cpp => &["cpp", "cc", "cxx", "hpp", "hh", "hxx"],
            Self::Java => &["java"],
            Self::Kotlin => &["kt", "kts"],
            Self::Blood => &["blood"],
            Self::Shell => &["sh", "bash", "zsh"],
        }
    }

    /// True when a filter for this language should let `other` through.
    /// `typescript` covers TSX files, `tsx` covers nothing else.
    #[must_use]
    pub fn covers(self, other: Self) -> bool {
        self == other || (self == Self::TypeScript && other == Self::Tsx)
    }

    /// True when `filter` lets this language through. An empty one lets every language through.
    pub(crate) fn is_among(self, filter: &[Self]) -> bool {
        filter.is_empty() || filter.iter().any(|wanted| wanted.covers(self))
    }

    /// The tree-sitter grammar, or `None` for languages read by the line scanner.
    pub(crate) fn grammar(self) -> Option<tree_sitter::Language> {
        Some(match self {
            Self::Swift => tree_sitter_swift::LANGUAGE.into(),
            Self::TypeScript => tree_sitter_typescript::LANGUAGE_TYPESCRIPT.into(),
            Self::Tsx => tree_sitter_typescript::LANGUAGE_TSX.into(),
            Self::JavaScript => tree_sitter_javascript::LANGUAGE.into(),
            Self::Rust => tree_sitter_rust::LANGUAGE.into(),
            Self::Python => tree_sitter_python::LANGUAGE.into(),
            Self::Go => tree_sitter_go::LANGUAGE.into(),
            Self::C | Self::Cpp | Self::Java | Self::Kotlin | Self::Blood | Self::Shell => {
                return None;
            }
        })
    }

    /// True for JavaScript and TypeScript, where `$` is a letter.
    pub(crate) fn is_ecma(self) -> bool {
        matches!(self, Self::TypeScript | Self::Tsx | Self::JavaScript)
    }

    /// Shell scripts often hold inline credentials, so a script that speaks of secrets is
    /// treated like configuration.
    pub(crate) fn may_name_secrets(self) -> bool {
        self != Self::Shell
    }
}

impl fmt::Display for Language {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

impl FromStr for Language {
    type Err = Error;

    /// Accepts a name, a file extension or a common alias such as `golang` and `c++`.
    fn from_str(given: &str) -> Result<Self, Error> {
        let name = given.trim_start_matches('.').to_ascii_lowercase();
        let known = Self::ALL.iter().find(|l| l.name() == name).copied();
        known
            .or_else(|| Self::with_extension(&name))
            .or(match name.as_str() {
                "golang" => Some(Self::Go),
                "c++" => Some(Self::Cpp),
                _ => None,
            })
            .ok_or_else(|| Error::UnknownLanguage {
                path: text::squeeze(given),
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_grammar_loads_in_the_linked_runtime() {
        for language in Language::ALL {
            if let Some(grammar) = language.grammar() {
                let loaded = tree_sitter::Parser::new().set_language(&grammar);
                assert!(loaded.is_ok(), "{language}");
            }
        }
    }

    #[test]
    fn names_extensions_and_aliases_parse() {
        for language in Language::ALL {
            assert_eq!(language.name().parse::<Language>().ok(), Some(*language));
            for extension in language.extensions() {
                assert_eq!(extension.parse::<Language>().ok(), Some(*language));
            }
        }
        assert_eq!(".TS".parse::<Language>().ok(), Some(Language::TypeScript));
        assert_eq!("golang".parse::<Language>().ok(), Some(Language::Go));
        assert!("cobol".parse::<Language>().is_err());
    }

    #[test]
    fn typescript_covers_tsx_but_not_the_reverse() {
        assert!(Language::TypeScript.covers(Language::Tsx));
        assert!(!Language::Tsx.covers(Language::TypeScript));
    }
}
