use super::{Context, Definition, bound_names};
use crate::SymbolKind as Kind;
use tree_sitter::Node;

pub(super) fn define<'t>(
    cx: &Context<'_, 't>,
    node: Node<'t>,
    kind: &str,
) -> Option<Definition<'t>> {
    let new = |kind| {
        let name = node.child_by_field_name("name")?;
        Some(Definition::new(kind, cx.text(name), node).named_at(name))
    };
    Some(match kind {
        "function_declaration" => new(Kind::Function)?.function(),
        "method_declaration" => new(Kind::Method)?.function().receiver(receiver(cx, node)),
        "method_elem" => new(Kind::Method)?,
        "type_spec" | "type_alias" => type_spec(cx, node)?,
        "const_spec" | "var_spec" if !cx.is_local() => {
            let name = node.child_by_field_name("name")?;
            let keyword = if kind == "var_spec" { "var" } else { "const" };
            let value = node.child_by_field_name("value");
            let exported = cx.text(name).starts_with(char::is_uppercase);
            grouped(cx, node, name, Kind::Constant, keyword)
                .head_to(value.map_or(node.end_byte(), |v| v.start_byte()))
                .aliases(other_names(cx, node))
                .detail_if(!exported)
        }
        "field_declaration" => field(cx, node)?,
        _ => return None,
    })
}

/// Name and type of a struct field, without its tag. An embedded type is its own name.
fn field<'t>(cx: &Context<'_, 't>, node: Node<'t>) -> Option<Definition<'t>> {
    let shape = node.child_by_field_name("type")?;
    let name = node.child_by_field_name("name");
    let embedded = || {
        let path = cx.text(shape).split('[').next()?;
        path.rsplit(['.', '*']).next()
    };
    let text = match name {
        Some(name) => cx.text(name),
        None => embedded()?,
    };
    let field = Definition::new(Kind::Field, text, node)
        .named_at(name.unwrap_or(shape))
        .head_to(shape.end_byte())
        .aliases(other_names(cx, node));
    // The fields of a nameless struct are part of the signature around them.
    Some(field.detail_if(cx.parent() != Some(Kind::Struct)))
}

fn type_spec<'t>(cx: &Context<'_, 't>, node: Node<'t>) -> Option<Definition<'t>> {
    let name = node.child_by_field_name("name")?;
    let shape = node.child_by_field_name("type")?;
    let kind = match shape.kind() {
        "struct_type" => Kind::Struct,
        "interface_type" => Kind::Interface,
        _ => Kind::Type,
    };
    let brace = cx.text(shape).find('{').filter(|_| kind != Kind::Type);
    let head_end = brace.map_or(node.end_byte(), |at| shape.start_byte() + at);
    Some(grouped(cx, node, name, kind, "type").head_to(head_end))
}

/// `type`, `const` and `var` may group several definitions in parentheses. One on its own is
/// shown with its keyword because it covers the whole declaration. One in a group is not, so
/// the keyword is added.
fn grouped<'t>(
    cx: &Context<'_, 't>,
    spec: Node<'t>,
    name: Node<'t>,
    kind: Kind,
    keyword: &'static str,
) -> Definition<'t> {
    let definition = Definition::new(kind, cx.text(name), spec).named_at(name);
    let around = cx
        .ancestors()
        .next()
        .filter(|p| p.kind().ends_with("_declaration"));
    match around.filter(|p| p.child(1) == Some(spec)) {
        Some(declaration) => definition.within(declaration),
        None => definition.keyword(keyword),
    }
}

fn other_names<'t>(cx: &Context<'_, 't>, node: Node<'t>) -> Vec<String> {
    let names = bound_names(node);
    names
        .iter()
        .skip(1)
        .filter(|n| n.is_named())
        .map(|n| cx.text(*n).to_owned())
        .collect()
}

/// `Cache` in `func (c *Cache[K, V]) Get()`.
fn receiver<'t>(cx: &Context<'_, 't>, method: Node<'t>) -> Option<String> {
    let list = method.child_by_field_name("receiver")?;
    let kind = list.named_child(0)?.child_by_field_name("type")?;
    let name = cx.text(kind).trim_start_matches(['*', '(', ' ']);
    name.split(['[', ')', ' ']).next().map(str::to_owned)
}
