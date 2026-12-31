//! The language-independent shape of a definition.

use std::fmt;

/// What a definition is. Names are shared across languages: `fn`, `func` and `def` are all
/// [`SymbolKind::Function`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
#[expect(
    missing_docs,
    reason = "the variants are the names of common language constructs"
)]
pub enum SymbolKind {
    Function,
    Method,
    /// A function whose name marks it as a UI component.
    Component,
    Macro,
    Class,
    Struct,
    Enum,
    Union,
    Actor,
    Interface,
    Protocol,
    Trait,
    Impl,
    Extension,
    Module,
    Type,
    Constant,
    Property,
    Field,
    Reexport,
}

impl SymbolKind {
    /// The lowercase name used in output.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Function => "function",
            Self::Method => "method",
            Self::Component => "component",
            Self::Macro => "macro",
            Self::Class => "class",
            Self::Struct => "struct",
            Self::Enum => "enum",
            Self::Union => "union",
            Self::Actor => "actor",
            Self::Interface => "interface",
            Self::Protocol => "protocol",
            Self::Trait => "trait",
            Self::Impl => "impl",
            Self::Extension => "extension",
            Self::Module => "module",
            Self::Type => "type",
            Self::Constant => "constant",
            Self::Property => "property",
            Self::Field => "field",
            Self::Reexport => "reexport",
        }
    }

    /// True for a block that adds members to a type defined elsewhere.
    #[must_use]
    pub fn extends_type(self) -> bool {
        matches!(self, Self::Impl | Self::Extension)
    }
}

impl fmt::Display for SymbolKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// A range of lines, 1-based and inclusive.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[expect(clippy::exhaustive_structs, reason = "a range has two ends")]
pub struct LineSpan {
    /// The first line.
    pub start: usize,
    /// The last line.
    pub end: usize,
}

impl LineSpan {
    /// True when `line` is in the range.
    #[must_use]
    pub fn contains(self, line: usize) -> bool {
        (self.start..=self.end).contains(&line)
    }

    /// True when `other` lies inside this range and is not the same range.
    #[must_use]
    pub fn encloses(self, other: Self) -> bool {
        self != other && self.start <= other.start && other.end <= self.end
    }
}

/// `12-40`, or `12` for a single line.
impl fmt::Display for LineSpan {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.start == self.end {
            write!(f, "{}", self.start)
        } else {
            write!(f, "{}-{}", self.start, self.end)
        }
    }
}

/// One definition in a file.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Symbol {
    /// What it is.
    pub kind: SymbolKind,
    /// Its own name, without the enclosing ones.
    pub name: String,
    /// Further names bound by the same declaration, as in `case north, south`.
    pub aliases: Vec<String>,
    /// The type it belongs to when it is not written inside it, as with Go methods.
    pub receiver: Option<String>,
    /// Attributes and decorators, each on one line. Long argument lists are cut after the first
    /// argument, and hints for a compiler or linter are left out.
    pub attrs: Vec<String>,
    /// The declaration on one line, without body, comments, attributes and initial values.
    pub signature: String,
    /// The lines it covers, including attributes and decorators.
    pub span: LineSpan,
    /// Where the comment that documents it starts, when one is right above `span`.
    pub doc_line: Option<usize>,
    /// The line its name is on.
    pub name_line: usize,
    /// Findable by name but left out of outlines: private values, local functions, and members
    /// that the signature around them shows already.
    pub detail: bool,
    /// State or data rather than code: a field, an enum case or a stored property. Outlines that
    /// run out of room fold these first.
    pub stored: bool,
    /// Outlined as one line with a count, as with Rust test modules.
    pub folded: bool,
    /// Definitions written inside it.
    pub children: Vec<Symbol>,
}

impl Symbol {
    /// True when `name` is the name or one of the aliases.
    #[must_use]
    pub fn answers_to(&self, name: &str) -> bool {
        self.name == name || self.aliases.iter().any(|a| a == name)
    }

    /// Children that belong in an outline.
    pub fn outlined(&self) -> impl Iterator<Item = &Self> {
        self.children.iter().filter(|c| !c.detail)
    }
}
