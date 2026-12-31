//! Suggestions for a symbol that is not there.

use crate::{Located, slice::Candidate};

const MAX_SUGGESTIONS: usize = 8;
/// Typing errors that are forgiven: letters added, left out, changed or swapped.
const MAX_EDITS: usize = 2;
/// Longer names are only compared as a whole.
const NAME_CHARS: usize = 64;

/// How close a name is to the wanted one, best first.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Match {
    OtherCase,
    Edits(usize),
    Part,
}

/// Definitions the caller may have meant. Between equally close names, those with the wanted
/// qualifiers come first, then those that outlines show, then the first in the file.
pub(crate) fn similar(all: &[Candidate<'_>], name: &str, qualifiers: &[&str]) -> Vec<Located> {
    let wanted = name.to_lowercase();
    let mut found: Vec<_> = all
        .iter()
        .filter_map(|candidate| {
            let symbol = candidate.symbol;
            let names = std::iter::once(&symbol.name).chain(&symbol.aliases);
            let close = names
                .filter_map(|n| compare(&wanted, &n.to_lowercase()))
                .min()?;
            let elsewhere = !candidate.enclosing().ends_with(qualifiers);
            Some(((close, elsewhere, symbol.detail), candidate))
        })
        .collect();
    // The sort is stable, so the order in the file decides last.
    found.sort_by_key(|(rank, _)| *rank);
    let mut suggestions: Vec<Located> = Vec::new();
    for (_, candidate) in found {
        if suggestions.len() == MAX_SUGGESTIONS {
            break;
        }
        suggestions.push(candidate.locate());
    }
    suggestions
}

fn compare(wanted: &str, name: &str) -> Option<Match> {
    if wanted == name {
        return Some(Match::OtherCase);
    }
    if let Some(edits) = edits(wanted, name) {
        return Some(Match::Edits(edits));
    }
    let is_part = name.len() > 2 && (name.contains(wanted) || wanted.contains(name));
    is_part.then_some(Match::Part)
}

/// The Damerau-Levenshtein distance, unless it is too large to be a typing error. In short names,
/// fewer changes are enough to match almost anything.
fn edits(a: &str, b: &str) -> Option<usize> {
    let a: Vec<char> = a.chars().take(NAME_CHARS + 1).collect();
    let b: Vec<char> = b.chars().take(NAME_CHARS + 1).collect();
    let (short, long) = (a.len().min(b.len()), a.len().max(b.len()));
    let allowed = match short {
        0 | 1 => 0,
        2 | 3 => 1,
        _ => MAX_EDITS,
    };
    if long > NAME_CHARS || long - short > allowed {
        return None;
    }
    // Rows of the usual table. `previous[j]` is the distance between `a[..i]` and `b[..j]`.
    let mut before: Vec<usize> = Vec::new();
    let mut previous: Vec<usize> = (0..=b.len()).collect();
    for (i, x) in a.iter().enumerate() {
        let mut row = vec![i + 1];
        for (j, y) in b.iter().enumerate() {
            let at = |row: &[usize], j: usize| row.get(j).copied().unwrap_or(usize::MAX / 2);
            let mut best = at(&previous, j) + usize::from(x != y);
            best = best.min(at(&previous, j + 1) + 1).min(at(&row, j) + 1);
            let swapped = i > 0 && j > 0 && a.get(i - 1) == Some(y) && b.get(j - 1) == Some(x);
            if swapped {
                best = best.min(at(&before, j - 1) + 1);
            }
            row.push(best);
        }
        if row.iter().min().is_none_or(|least| *least > allowed) {
            return None;
        }
        before = std::mem::replace(&mut previous, row);
    }
    previous.last().copied().filter(|edits| *edits <= allowed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn typing_errors_are_counted() {
        for (a, b, distance) in [
            ("reserve", "resreve", Some(1)),
            ("release", "relese", Some(1)),
            ("release", "relaese", Some(1)),
            ("reserve", "resvere", Some(2)),
            ("reserve", "refresh", None),
            ("open", "opne", Some(1)),
            ("get", "gte", Some(1)),
            ("get", "put", None),
            ("id", "di", Some(1)),
            ("a", "b", None),
            ("naïve", "naive", Some(1)),
            ("", "a", None),
        ] {
            assert_eq!(edits(a, b), distance, "{a} {b}");
            assert_eq!(edits(b, a), distance, "{b} {a}");
        }
        assert_eq!(edits(&"a".repeat(65), &"a".repeat(64)), None);
    }

    #[test]
    fn kinds_of_matches_are_ranked() {
        assert!(Match::OtherCase < Match::Edits(1));
        assert!(Match::Edits(1) < Match::Edits(2));
        assert!(Match::Edits(2) < Match::Part);
        assert!(compare("id", "identifier").is_some_and(|m| m == Match::Part));
        assert!(compare("identifier", "id").is_none());
    }
}
