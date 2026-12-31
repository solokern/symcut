//! Attributes and decorators on one short line each, without those that only speak to a compiler.

use crate::{Language, text};

/// An attribute is shown whole up to this length. Then later arguments are left out.
const ATTRIBUTE_CHARS: usize = 80;
/// The first argument is a route, a condition or a name, so it is kept when others are not.
const FIRST_ARGUMENT_CHARS: usize = 120;
/// All attributes of one definition together.
const TOTAL_CHARS: usize = 240;
/// Enough source for everything above, whatever its layout.
const SOURCE_BYTES: usize = 4 << 10;

/// The attributes worth showing, from their source text.
pub(super) fn compact<'a>(
    language: Language,
    attributes: impl IntoIterator<Item = &'a str>,
) -> Vec<String> {
    let mut shown = Vec::new();
    let mut left = TOTAL_CHARS;
    for attribute in attributes {
        if is_noise(language, name(attribute)) {
            continue;
        }
        let line = shorten(&text::one_line(text::head_of(attribute, SOURCE_BYTES)));
        let Some(rest) = left.checked_sub(line.chars().count()) else {
            shown.push("…".to_owned());
            break;
        };
        left = rest;
        shown.push(line);
    }
    shown
}

/// `app.get` in `@app.get("/")`, `serde` in `#[serde(default)]`.
fn name(attribute: &str) -> &str {
    let bare = attribute.trim_start_matches(['#', '@', '[', '!', ' ']);
    let end = bare.find(|c: char| !(c.is_alphanumeric() || matches!(c, '_' | '.' | ':')));
    end.and_then(|end| bare.get(..end)).unwrap_or(bare)
}

/// Lint levels, optimizer hints and the like: they do not change what a caller has to know.
fn is_noise(language: Language, name: &str) -> bool {
    let names: &[&str] = match language {
        Language::Rust | Language::Blood => &[
            "allow",
            "automatically_derived",
            "cold",
            "coverage",
            "deny",
            "doc",
            "expect",
            "forbid",
            "inline",
            "must_use",
            "optimize",
            "track_caller",
            "warn",
        ],
        Language::Swift => &[
            "discardableResult",
            "frozen",
            "inlinable",
            "inline",
            "usableFromInline",
            "warn_unqualified_access",
        ],
        Language::Python => &["functools.wraps", "no_type_check", "wraps"],
        Language::Java | Language::Kotlin => &[
            "FunctionalInterface",
            "Override",
            "SafeVarargs",
            "Suppress",
            "SuppressWarnings",
        ],
        _ => &[],
    };
    let tools = ["clippy::", "diagnostic::", "rustfmt::"];
    names.contains(&name)
        || (language == Language::Rust && tools.iter().any(|tool| name.starts_with(tool)))
        // `@_alwaysEmitIntoClient` and other attributes that are not part of the language.
        || (language == Language::Swift && name.starts_with('_'))
}

/// `@app.post("/orders", response_model=Order, …)`
fn shorten(line: &str) -> String {
    if line.chars().count() <= ATTRIBUTE_CHARS {
        return line.to_owned();
    }
    let Some((head, inside)) = line.split_once('(') else {
        return text::clip(line, ATTRIBUTE_CHARS).into_owned();
    };
    let mut short = format!("{head}(");
    let mut arguments = Arguments(Some(inside));
    if let Some(first) = arguments.next() {
        short.push_str(&text::clip(first, FIRST_ARGUMENT_CHARS));
    }
    for argument in arguments {
        let length = short.chars().count() + argument.chars().count();
        if length + ", , …)".len() > ATTRIBUTE_CHARS {
            short.push_str(", …");
            break;
        }
        short.push_str(", ");
        short.push_str(argument);
    }
    short.push_str(if line.starts_with('#') { ")]" } else { ")" });
    short
}

/// Splits `"/a", b=[1, 2]) rest` into `"/a"` and `b=[1, 2]`.
struct Arguments<'a>(Option<&'a str>);

impl<'a> Iterator for Arguments<'a> {
    type Item = &'a str;

    fn next(&mut self) -> Option<&'a str> {
        let text = self.0.take()?;
        let mut depth = 0usize;
        let mut quote = None;
        let mut escaped = false;
        for (at, c) in text.char_indices() {
            if let Some(open) = quote {
                if !escaped && c == open {
                    quote = None;
                }
                escaped = !escaped && c == '\\';
                continue;
            }
            match c {
                '"' | '\'' | '`' => {
                    // A lone quote belongs to a lifetime.
                    let rest = text.get(at + 1..).unwrap_or_default();
                    quote = rest.contains(c).then_some(c);
                }
                '(' | '[' | '{' => depth += 1,
                ',' if depth == 0 => {
                    self.0 = text.get(at + 1..);
                    return text.get(..at).map(str::trim);
                }
                ')' | ']' | '}' => match depth.checked_sub(1) {
                    Some(less) => depth = less,
                    None => return text.get(..at).map(str::trim).filter(|a| !a.is_empty()),
                },
                _ => {}
            }
        }
        Some(text.trim()).filter(|a| !a.is_empty())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn one(language: Language, raw: &str) -> String {
        compact(language, [raw]).join(" ")
    }

    #[test]
    fn short_attributes_stay_whole_on_one_line() {
        let python = |raw| one(Language::Python, raw);
        assert_eq!(python("@property"), "@property");
        assert_eq!(
            python("@app.get(\n    \"/a\",\n    tags=[\"x\"],\n)"),
            "@app.get(\"/a\", tags=[\"x\"])"
        );
        assert_eq!(one(Language::Rust, "#[cfg(test)]"), "#[cfg(test)]");
    }

    #[test]
    fn long_attributes_keep_their_first_argument() {
        let raw = "@router.post(\"/users/{id}\", response_model=User, tags=[\"a, b\", \"c\"], \
                   dependencies=[Depends(auth)], summary=\"Creates a user, or not\")";
        assert_eq!(
            one(Language::Python, raw),
            "@router.post(\"/users/{id}\", response_model=User, tags=[\"a, b\", \"c\"], …)"
        );
        let gate = format!("#[cfg(any({}))]", ["feature = \"abc\""; 9].join(", "));
        let short = one(Language::Rust, &gate);
        assert!(
            short.starts_with("#[cfg(any(feature = \"abc\", "),
            "{short}"
        );
        assert!(short.ends_with("…)]"), "{short}");
        assert!(short.chars().count() <= FIRST_ARGUMENT_CHARS + 10);
        let route = format!("@Get(\"/{}\", 1)", "a".repeat(90));
        assert_eq!(one(Language::TypeScript, &route), route.replace(" 1", " …"));
    }

    #[test]
    fn compiler_noise_is_dropped() {
        for (language, raw) in [
            (Language::Rust, "#[inline(always)]"),
            (Language::Rust, "#[must_use = \"why\"]"),
            (Language::Rust, "#[allow(clippy::all)]"),
            (Language::Rust, "#[rustfmt::skip]"),
            (Language::Swift, "@discardableResult"),
            (Language::Swift, "@_spi(Internal)"),
            (Language::Python, "@wraps(function)"),
            (Language::Java, "@Override"),
        ] {
            assert_eq!(one(language, raw), "", "{raw}");
        }
        assert_eq!(one(Language::Python, "@inline"), "@inline");
    }

    #[test]
    fn many_attributes_are_cut() {
        let shown = compact(Language::Python, vec!["@decorator_with_a_name"; 10_000]);
        assert_eq!(shown.last().map(String::as_str), Some("…"));
        assert!(shown.len() < 15);
    }
}
