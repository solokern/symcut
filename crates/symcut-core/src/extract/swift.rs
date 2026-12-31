use super::{Context, Definition, bound_names, child_of_kind};
use crate::{SymbolKind as Kind, text::squeeze};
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
        "class_declaration" => {
            let name = node.child_by_field_name("name")?;
            let kind = match cx.field(node, "declaration_kind")? {
                "struct" => Kind::Struct,
                "enum" => Kind::Enum,
                "actor" => Kind::Actor,
                "extension" => Kind::Extension,
                _ => Kind::Class,
            };
            // `extension Array<Int>` still extends `Array`.
            let full = squeeze(cx.text(name));
            let base = full.split('<').next()?.trim();
            Definition::new(kind, base, node).named_at(name)
        }
        "protocol_declaration" => new(Kind::Protocol)?,
        "function_declaration" | "protocol_function_declaration" => {
            let member = cx.parent().is_some();
            new(if member { Kind::Method } else { Kind::Function })?.function()
        }
        "init_declaration" => Definition::new(Kind::Method, "init", node).function(),
        "deinit_declaration" => Definition::new(Kind::Method, "deinit", node).function(),
        "subscript_declaration" => {
            let body = child_of_kind(node, "computed_property");
            Definition::new(Kind::Method, "subscript", node)
                .head_to(body.map_or(node.end_byte(), |b| b.start_byte()))
                .function()
        }
        "property_declaration" if !cx.is_local() => property(cx, node)?,
        "protocol_property_declaration" => {
            let name = node.child_by_field_name("name")?;
            Definition::new(Kind::Property, bound(cx, name), node).named_at(name)
        }
        "typealias_declaration" | "associatedtype_declaration" => new(Kind::Type)?,
        "macro_declaration" => {
            let name = child_of_kind(node, "simple_identifier")?;
            Definition::new(Kind::Macro, cx.text(name), node).named_at(name)
        }
        "enum_entry" => enum_entry(cx, node)?,
        _ => return None,
    })
}

/// `case north, south` binds several names. Raw values are not shown.
fn enum_entry<'t>(cx: &Context<'_, 't>, node: Node<'t>) -> Option<Definition<'t>> {
    let names = bound_names(node);
    let mut names = names.iter().map(|n| cx.text(*n).to_owned());
    let entry = Definition::new(Kind::Field, &names.next()?, node);
    let others: Vec<String> = names.collect();
    let entry = match node.child_by_field_name("raw_value") {
        Some(value) => {
            let rest = others.iter().flat_map(|name| [", ", name]).collect();
            entry.head_to(value.start_byte()).tail(rest)
        }
        None => entry,
    };
    Some(entry.aliases(others))
}

/// Stored properties are shown without their value, computed ones hold code.
fn property<'t>(cx: &Context<'_, 't>, node: Node<'t>) -> Option<Definition<'t>> {
    let name = node.child_by_field_name("name")?;
    let property = Definition::new(Kind::Property, bound(cx, name), node).named_at(name);
    let computed = node
        .child_by_field_name("computed_value")
        .or_else(|| child_of_kind(node, "computed_property"));
    if let Some(code) = computed {
        return Some(property.head_to(code.start_byte()).function());
    }
    let value = node.child_by_field_name("value");
    let observers = || child_of_kind(node, "willset_didset_block");
    let end = value.or_else(observers);
    // Without an annotation, `Store(…)` is all there is to tell the type.
    let callee = value
        .filter(|_| child_of_kind(node, "type_annotation").is_none())
        .and_then(|v| cx.callee(v));
    Some(
        property
            .head_to(end.map_or(node.end_byte(), |e| e.start_byte()))
            .tail(callee.map(|c| format!(" = {c}(…)")).unwrap_or_default())
            .stored(),
    )
}

/// The name in a pattern such as `count: Int`.
fn bound<'a, 't>(cx: &Context<'a, 't>, pattern: Node<'t>) -> &'a str {
    cx.field(pattern, "bound_identifier")
        .unwrap_or(cx.text(pattern))
}
