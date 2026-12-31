//! Visits a syntax tree and collects what it defines.

use super::{Definition, MAX_NESTING, ecma, go, leading::Leading, python, rust, swift};
use crate::{Language, Symbol, SymbolKind};
use tree_sitter::{Node, Tree};

/// Longest callee shown for `const X = callee(…)`.
const CALLEE_BYTES: usize = 40;

/// A node whose children are being visited.
struct Level<'t> {
    node: Node<'t>,
    /// What was written before `node`.
    leading: Leading<'t>,
    /// What was written before the child that comes next.
    pending: Leading<'t>,
    /// The definition made by `node`, waiting for its children.
    symbol: Option<Box<Symbol>>,
    children: Vec<Symbol>,
    /// The closest enclosing definition.
    parent: Option<SymbolKind>,
    /// How many definitions are around the children.
    nesting: usize,
    /// Inside a function body, where definitions are local.
    local: bool,
}

/// Where a node is, for the language modules.
pub(super) struct Context<'a, 't> {
    pub(super) source: &'a str,
    pub(super) language: Language,
    levels: &'a [Level<'t>],
    /// What was written before the current node.
    leading: &'a Leading<'t>,
}

impl<'a, 't> Context<'a, 't> {
    pub(super) fn text(&self, node: Node<'t>) -> &'a str {
        self.source.get(node.byte_range()).unwrap_or_default()
    }

    pub(super) fn field(&self, node: Node<'t>, name: &str) -> Option<&'a str> {
        node.child_by_field_name(name).map(|child| self.text(child))
    }

    pub(super) fn parent(&self) -> Option<SymbolKind> {
        self.levels.last().and_then(|level| level.parent)
    }

    pub(super) fn is_local(&self) -> bool {
        self.levels.last().is_some_and(|level| level.local)
    }

    /// Attributes written before the current node, in order.
    pub(super) fn attributes(&self) -> &'a [Node<'t>] {
        &self.leading.attributes
    }

    /// What was written before `whole`, which is the current node or one around it, and before
    /// the nodes between them. Outermost first.
    pub(super) fn leading(&self, whole: Node<'t>) -> Vec<&'a Leading<'t>> {
        let start = whole.start_byte();
        let apart = |level: &Level<'_>| level.symbol.is_some() || level.node.start_byte() < start;
        let from = self.levels.iter().rposition(apart).map_or(0, |at| at + 1);
        let around = self.levels.get(from..).unwrap_or_default();
        around
            .iter()
            .map(|level| &level.leading)
            .chain([self.leading])
            .collect()
    }

    /// The called name in `memo(…)`, `z.object(…)` or `new Map(…)`. Arguments are never shown.
    pub(super) fn callee(&self, value: Node<'t>) -> Option<String> {
        let (keyword, text) = match self.field(value, "function") {
            Some(function) => ("", function),
            None if value.kind() == "call_expression" => ("", self.text(value.named_child(0)?)),
            None => ("new ", self.field(value, "constructor")?),
        };
        let plain = |c: char| c.is_alphanumeric() || matches!(c, '.' | '_' | '$');
        let is_short = text.len() <= CALLEE_BYTES && text.chars().all(plain);
        is_short.then(|| format!("{keyword}{text}"))
    }

    /// Enclosing nodes, closest first. `Node::parent` would search from the root every time.
    pub(super) fn ancestors(&self) -> impl Iterator<Item = Node<'t>> + 'a {
        self.levels.iter().rev().map(|level| level.node)
    }

    fn define(&self, node: Node<'t>, kind: &str) -> Option<Definition<'t>> {
        match self.language {
            Language::Rust => rust::define(self, node, kind),
            Language::Swift => swift::define(self, node, kind),
            Language::Python => python::define(self, node, kind),
            Language::Go => go::define(self, node, kind),
            _ => ecma::define(self, node, kind),
        }
    }

    /// Looks at a named node before its children are visited.
    fn enter(&self, node: Node<'t>, kind: &str) -> Level<'t> {
        let mut level = Level {
            local: self.is_local() || is_closure(kind),
            parent: self.parent(),
            nesting: self.levels.last().map_or(0, |level| level.nesting),
            ..Level::new(node)
        };
        if level.nesting >= MAX_NESTING {
            return level;
        }
        if let Some(definition) = self.define(node, kind) {
            level.local |= definition.opens_function();
            let mut symbol = definition.into_symbol(self, node);
            symbol.detail |= self.is_local();
            level.parent = Some(symbol.kind);
            level.nesting += 1;
            level.symbol = Some(Box::new(symbol));
        }
        level
    }
}

impl<'t> Level<'t> {
    fn new(node: Node<'t>) -> Self {
        Self {
            node,
            leading: Leading::default(),
            pending: Leading::default(),
            symbol: None,
            children: Vec::new(),
            parent: None,
            nesting: 0,
            local: false,
        }
    }
}

/// Visits the tree without recursion: hostile input can nest deeper than any stack.
pub(super) fn collect(tree: &Tree, source: &str, language: Language) -> Vec<Symbol> {
    let mut cursor = tree.walk();
    let mut levels = vec![Level::new(tree.root_node())];
    if !cursor.goto_first_child() {
        return Vec::new();
    }
    loop {
        let node = cursor.node();
        // Keywords and punctuation, such as `export`, define nothing and separate nothing.
        if node.is_named() {
            let kind = node.kind();
            let pending = levels.last_mut().map(|level| &mut level.pending);
            let is_leading = pending.is_some_and(|p| p.add(source, language, node, kind));
            if !is_leading {
                let leading = levels
                    .last_mut()
                    .map(|level| std::mem::take(&mut level.pending))
                    .unwrap_or_default();
                let mut next = Context {
                    source,
                    language,
                    levels: &levels,
                    leading: &leading,
                }
                .enter(node, kind);
                next.leading = leading;
                if cursor.goto_first_child() {
                    levels.push(next);
                    continue;
                }
                attach(&mut levels, next);
            }
        }
        while !cursor.goto_next_sibling() {
            let Some(done) = levels.pop() else {
                return Vec::new();
            };
            if !cursor.goto_parent() || levels.is_empty() {
                return done.children;
            }
            attach(&mut levels, done);
        }
    }
}

/// Hands a finished level to the one around it.
fn attach(levels: &mut [Level<'_>], done: Level<'_>) {
    let Some(around) = levels.last_mut() else {
        return;
    };
    match done.symbol {
        Some(mut symbol) => {
            symbol.children = done.children;
            around.children.push(*symbol);
        }
        None if around.children.is_empty() => around.children = done.children,
        None => around.children.extend(done.children),
    }
}

/// A nameless function: what it holds is local.
pub(super) fn is_closure(kind: &str) -> bool {
    matches!(
        kind,
        "arrow_function"
            | "function_expression"
            | "generator_function"
            | "closure_expression"
            | "lambda_literal"
            | "lambda"
            | "func_literal"
    )
}
