//! A definition found at a node, before its children are known.

use super::Context;
use crate::{LineSpan, Symbol, SymbolKind, text};
use tree_sitter::Node;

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
    /// Where it starts when attributes or decorators come first.
    first_row: usize,
    name_row: usize,
    aliases: Vec<String>,
    receiver: Option<String>,
    opens_function: bool,
    detail: bool,
    folded: bool,
}

impl<'t> Definition<'t> {
    /// The signature runs up to the body of `whole`, or to its end when it has none.
    pub(super) fn new(kind: SymbolKind, name: &str, whole: Node<'t>) -> Self {
        let row = whole.start_position().row;
        Self {
            kind,
            name: name.to_owned(),
            whole,
            head_end: body_start(whole),
            keyword: "",
            tail: String::new(),
            first_row: row,
            name_row: row,
            aliases: Vec::new(),
            receiver: None,
            opens_function: false,
            detail: false,
            folded: false,
        }
    }

    pub(super) fn head_to(mut self, byte: usize) -> Self {
        self.head_end = byte;
        self
    }

    /// Covers a larger node than the one that carries the name and body.
    pub(super) fn within(mut self, whole: Node<'t>) -> Self {
        self.first_row = whole.start_position().row;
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

    /// Moves the first line up to include attributes or decorators.
    pub(super) fn starting_at(mut self, node: Node<'t>) -> Self {
        self.first_row = self.first_row.min(node.start_position().row);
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

    pub(super) fn folded_if(mut self, folded: bool) -> Self {
        self.folded = folded;
        self
    }

    pub(super) fn opens_function(&self) -> bool {
        self.opens_function
    }

    pub(super) fn into_symbol(self, cx: &Context<'_, 't>) -> Symbol {
        let end = self.whole.end_position();
        // A node that ends with its newline ends on the line before.
        let ends_early = end.column == 0 && end.row > self.whole.start_position().row;
        let last_row = if ends_early { end.row - 1 } else { end.row };
        let head = head(cx, self.whole, self.head_end);
        let signature = format!("{} {head}{}", self.keyword, self.tail)
            .trim_start()
            .to_owned();
        Symbol {
            kind: self.kind,
            name: self.name,
            aliases: self.aliases,
            receiver: self.receiver,
            signature,
            span: LineSpan {
                start: self.first_row + 1,
                end: last_row + 1,
            },
            name_line: self.name_row + 1,
            detail: self.detail,
            folded: self.folded,
            children: Vec::new(),
        }
    }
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
        if child.start_byte() >= to {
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
    raw.push_str(cx.source.get(from..to).unwrap_or_default());
    text::signature(&raw)
}

fn is_trivia(kind: &str) -> bool {
    kind.ends_with("comment") || matches!(kind, "attribute" | "attribute_item" | "decorator")
}
