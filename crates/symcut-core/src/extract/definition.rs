//! A definition found at a node, before its children are known.

use super::{attrs, visit::Context};
use crate::{LineSpan, Symbol, SymbolKind, text};
use tree_sitter::Node;

/// A signature is cut long before this many bytes, so more source is not looked at.
const HEAD_BYTES: usize = 4 << 10;

#[expect(
    clippy::struct_excessive_bools,
    reason = "one switch per builder method"
)]
pub(super) struct Definition<'t> {
    kind: SymbolKind,
    name: String,
    /// What the definition covers, including keywords such as `export`.
    whole: Node<'t>,
    /// The byte where the signature stops.
    head_end: usize,
    /// Shown before the signature.
    keyword: &'static str,
    /// Shown after the signature.
    tail: String,
    name_row: usize,
    aliases: Vec<String>,
    receiver: Option<String>,
    opens_function: bool,
    detail: bool,
    stored: bool,
    folded: bool,
}

impl<'t> Definition<'t> {
    /// The signature runs up to the body of `whole`, or to its end when it has none.
    pub(super) fn new(kind: SymbolKind, name: &str, whole: Node<'t>) -> Self {
        Self {
            kind,
            name: name.to_owned(),
            whole,
            head_end: body_start(whole),
            keyword: "",
            tail: String::new(),
            name_row: whole.start_position().row,
            aliases: Vec::new(),
            receiver: None,
            opens_function: false,
            detail: false,
            stored: kind == SymbolKind::Field,
            folded: false,
        }
    }

    pub(super) fn head_to(mut self, byte: usize) -> Self {
        self.head_end = byte;
        self
    }

    /// Covers a larger node than the one that carries the name and body.
    pub(super) fn within(mut self, whole: Node<'t>) -> Self {
        self.whole = whole;
        self
    }

    pub(super) fn keyword(mut self, keyword: &'static str) -> Self {
        self.keyword = keyword;
        self
    }

    pub(super) fn tail(mut self, tail: String) -> Self {
        self.tail = tail;
        self
    }

    pub(super) fn named_at(mut self, name: Node<'t>) -> Self {
        self.name_row = name.start_position().row;
        self
    }

    pub(super) fn aliases(mut self, names: impl IntoIterator<Item = String>) -> Self {
        self.aliases.extend(names);
        self
    }

    pub(super) fn receiver(mut self, receiver: Option<String>) -> Self {
        self.receiver = receiver;
        self
    }

    /// Definitions inside it are local.
    pub(super) fn function(mut self) -> Self {
        self.opens_function = true;
        self
    }

    pub(super) fn detail_if(mut self, detail: bool) -> Self {
        self.detail |= detail;
        self
    }

    /// Holds a value rather than code. Fields always do.
    pub(super) fn stored(mut self) -> Self {
        self.stored = true;
        self
    }

    pub(super) fn folded_if(mut self, folded: bool) -> Self {
        self.folded = folded;
        self
    }

    pub(super) fn opens_function(&self) -> bool {
        self.opens_function
    }

    /// `node` is the one that made this definition: `whole`, or a node inside it.
    pub(super) fn into_symbol(self, cx: &Context<'_, 't>, node: Node<'t>) -> Symbol {
        let leading = cx.leading(self.whole);
        let before = leading.iter().flat_map(|l| l.attributes.iter().copied());
        let attributes: Vec<Node<'t>> = before.chain(own_attributes(node)).collect();
        let (first_row, last_row) = rows(self.whole);
        let first_row = attributes
            .iter()
            .map(|a| a.start_position().row)
            .fold(first_row, usize::min);
        let docs = leading.iter().rev().find_map(|l| l.docs_above(first_row));
        let head = head(cx, self.whole, self.head_end);
        let signature = format!("{} {head}{}", self.keyword, self.tail)
            .trim_start()
            .to_owned();
        Symbol {
            kind: self.kind,
            name: self.name,
            aliases: self.aliases,
            receiver: self.receiver,
            attrs: attrs::compact(cx.language, attributes.iter().map(|a| cx.text(*a))),
            signature,
            span: LineSpan {
                start: first_row + 1,
                end: last_row + 1,
            },
            doc_line: docs.map(|row| row + 1),
            name_line: self.name_row + 1,
            detail: self.detail,
            stored: self.stored,
            folded: self.folded,
            children: Vec::new(),
        }
    }
}

/// The first and last row a node covers. One that ends with its newline ends on the row before.
pub(super) fn rows(node: Node<'_>) -> (usize, usize) {
    let first = node.start_position().row;
    let end = node.end_position();
    let ends_early = end.column == 0 && end.row > first;
    (first, if ends_early { end.row - 1 } else { end.row })
}

/// Attributes that the grammar puts inside the definition, as Swift does with its modifiers.
fn own_attributes(node: Node<'_>) -> Vec<Node<'_>> {
    let mut found = Vec::new();
    let mut cursor = node.walk();
    for child in node.children(&mut cursor) {
        match child.kind() {
            "decorator" | "attribute" => found.push(child),
            "modifiers" => {
                let mut inside = child.walk();
                let modifiers = child.named_children(&mut inside);
                found.extend(modifiers.filter(|m| m.kind() == "attribute"));
            }
            kind if kind.ends_with("comment") => {}
            _ => break,
        }
    }
    found
}

/// The byte where a node's body starts, or its end when it has none.
pub(super) fn body_start(node: Node<'_>) -> usize {
    node.child_by_field_name("body")
        .map_or(node.end_byte(), |body| body.start_byte())
}

/// The source of `node` up to byte `to` on one line, without comments and attributes.
fn head(cx: &Context<'_, '_>, node: Node<'_>, to: usize) -> String {
    let mut raw = String::new();
    let mut from = node.start_byte();
    let mut cursor = node.walk();
    let mut inside = cursor.goto_first_child();
    while inside {
        let child = cursor.node();
        let room = HEAD_BYTES.saturating_sub(raw.len());
        if child.start_byte() >= to.min(from.saturating_add(room)) {
            break;
        }
        let cut = is_trivia(child.kind());
        if cut {
            raw.push_str(cx.source.get(from..child.start_byte()).unwrap_or_default());
            raw.push(' ');
            from = child.end_byte().min(to);
        }
        if !cut && cursor.goto_first_child() {
            continue;
        }
        while !cursor.goto_next_sibling() {
            if !cursor.goto_parent() {
                inside = false;
                break;
            }
        }
    }
    let rest = cx.source.get(from..to).unwrap_or_default();
    raw.push_str(text::head_of(rest, HEAD_BYTES.saturating_sub(raw.len())));
    text::signature(&raw)
}

fn is_trivia(kind: &str) -> bool {
    kind.ends_with("comment") || matches!(kind, "attribute" | "attribute_item" | "decorator")
}
