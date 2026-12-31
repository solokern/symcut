//! What is written right before a definition: attributes, and the comment that documents it.

use super::definition::rows;
use crate::Language;
use tree_sitter::Node;

/// Attributes and comments seen since the last node that was neither.
#[derive(Default)]
pub(super) struct Leading<'t> {
    /// Attributes and decorators, in order.
    pub(super) attributes: Vec<Node<'t>>,
    /// The first and last row of a documentation comment and what follows it without a gap.
    docs: Option<(usize, usize)>,
}

impl<'t> Leading<'t> {
    /// Takes in a node and returns true when it belongs to the definition after it.
    pub(super) fn add(
        &mut self,
        source: &str,
        language: Language,
        node: Node<'t>,
        kind: &str,
    ) -> bool {
        let is_attribute = matches!(kind, "attribute_item" | "decorator");
        if !is_attribute && !kind.ends_with("comment") {
            return false;
        }
        let (first, last) = rows(node);
        let docs = self.docs.filter(|(_, end)| end + 1 >= first);
        if is_attribute {
            self.attributes.push(node);
            self.docs = docs.map(|(start, _)| (start, last));
        } else if starts_a_line(source, node.start_byte()) {
            let comment = source.get(node.byte_range()).unwrap_or_default();
            let start = match docs {
                Some((start, _)) => Some(start),
                None => documents(language, comment).then_some(first),
            };
            self.docs = start.map(|start| (start, last));
        }
        true
    }

    /// The first row of the documentation that ends right above `row`.
    pub(super) fn docs_above(&self, row: usize) -> Option<usize> {
        let (start, end) = self.docs?;
        (end + 1 >= row && start < row).then_some(start)
    }
}

/// True when only white space comes before `at` on its line.
pub(super) fn starts_a_line(source: &str, at: usize) -> bool {
    let before = source.as_bytes().get(..at).unwrap_or_default();
    let previous = before.iter().rev().find(|b| !matches!(b, b' ' | b'\t'));
    matches!(previous, None | Some(b'\n'))
}

/// True for a comment that documents what follows, by the convention of the language.
pub(super) fn documents(language: Language, comment: &str) -> bool {
    match language {
        // A docstring is written inside its definition.
        Language::Python => false,
        // Any comment right above a definition is its documentation.
        Language::Go | Language::C | Language::Cpp => true,
        Language::Shell => !comment.starts_with("#!"),
        _ => {
            let line = comment.starts_with("///") && !comment.starts_with("////");
            let block = comment.starts_with("/**") && !comment.starts_with("/**/");
            line || block
        }
    }
}
