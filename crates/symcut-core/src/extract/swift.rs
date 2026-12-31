use super::{Context, Definition, bound_names, child_of_kind};
use crate::{SymbolKind as Kind, text::squeeze};
use tree_sitter::Node;

pub(super) fn define<'t>(cx: &Context<'_, 't>, node: Node<'t>) -> Option<Definition<'t>> {
    let name = node.child_by_field_name("name");
    let new = |kind| name.map(|n| Definition::new(kind, cx.text(n), node).named_at(n));
    Some(match node.kind() {
        "class_declaration" => {
            let kind = match cx.field(node, "declaration_kind")? {
                "struct" => Kind::Struct,
                "enum" => Kind::Enum,
                "actor" => Kind::Actor,
                "extension" => Kind::Extension,
                _ => Kind::Class,
            };
            // `extension Array<Int>` still extends `Array`.
            let full = squeeze(cx.text(name?));
            let base = full.split('<').next()?.trim();
            Definition::new(kind, base, node).named_at(name?)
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
            Definition::new(Kind::Property, bound(cx, name?), node).named_at(name?)
        }
        "typealias_declaration" | "associatedtype_declaration" => new(Kind::Type)?,
        "macro_declaration" => {
            let name = child_of_kind(node, "simple_identifier")?;
            Definition::new(Kind::Macro, cx.text(name), node).named_at(name)
        }
        "enum_entry" => {
            let names = bound_names(node);
            let mut names = names.iter().map(|n| cx.text(*n).to_owned());
            Definition::new(Kind::Field, &names.next()?, node)
                .aliases(names)
                .detail_if(true)
        }
        _ => return None,
    })
}

/// Stored members are detail. Computed ones hold code and are outlined.
fn property<'t>(cx: &Context<'_, 't>, node: Node<'t>) -> Option<Definition<'t>> {
    let name = node.child_by_field_name("name")?;
    let computed = node
        .child_by_field_name("computed_value")
        .or_else(|| child_of_kind(node, "computed_property"));
    let value = computed.or_else(|| node.child_by_field_name("value"));
    let property = Definition::new(Kind::Property, bound(cx, name), node)
        .named_at(name)
        .head_to(value.map_or(node.end_byte(), |v| v.start_byte()));
    Some(if computed.is_some() {
        property.function()
    } else {
        property.detail_if(cx.parent().is_some())
    })
}

/// The name in a pattern such as `count: Int`.
fn bound<'a, 't>(cx: &Context<'a, 't>, pattern: Node<'t>) -> &'a str {
    cx.field(pattern, "bound_identifier")
        .unwrap_or(cx.text(pattern))
}
