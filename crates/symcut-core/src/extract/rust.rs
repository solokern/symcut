use super::{Context, Definition, definition::body_start};
use crate::SymbolKind as Kind;
use tree_sitter::Node;

pub(super) fn define<'t>(cx: &Context<'_, 't>, node: Node<'t>) -> Option<Definition<'t>> {
    let member = matches!(cx.parent(), Some(Kind::Impl | Kind::Trait));
    let name = node.child_by_field_name("name");
    let new = |kind| name.map(|n| Definition::new(kind, cx.text(n), node).named_at(n));
    let definition = match node.kind() {
        "function_item" | "function_signature_item" => {
            new(if member { Kind::Method } else { Kind::Function })?.function()
        }
        "struct_item" => {
            let body = node.child_by_field_name("body");
            let is_tuple = body.is_some_and(|b| b.kind() == "ordered_field_declaration_list");
            let head_end = if is_tuple {
                node.end_byte()
            } else {
                body_start(node)
            };
            new(Kind::Struct)?.head_to(head_end)
        }
        "enum_item" => new(Kind::Enum)?,
        "union_item" => new(Kind::Union)?,
        "trait_item" => new(Kind::Trait)?,
        "impl_item" => {
            let mut target = node.child_by_field_name("type")?;
            if let Some(inner) = target.child_by_field_name("type") {
                target = inner;
            }
            Definition::new(Kind::Impl, cx.text(target).rsplit("::").next()?, node)
        }
        "mod_item" => {
            let inline = node.child_by_field_name("body").is_some();
            let is_test = cx.attributes().iter().any(|a| is_test(cx.text(*a)));
            let exported = cx.text(node).starts_with("pub");
            new(Kind::Module)?
                .folded_if(inline && is_test)
                .detail_if(!inline && !exported)
        }
        "const_item" | "static_item" => {
            let value = node.child_by_field_name("value");
            new(Kind::Constant)?.head_to(value.map_or(node.end_byte(), |v| v.start_byte()))
        }
        "type_item" | "associated_type" => new(Kind::Type)?,
        "macro_definition" => {
            // `macro_rules! name`, without the rules.
            new(Kind::Macro)?.head_to(name?.end_byte())
        }
        "field_declaration" | "enum_variant" => new(Kind::Field)?.detail_if(true),
        _ => return None,
    };
    Some(match cx.attributes().first() {
        Some(attribute) => definition.starting_at(*attribute),
        None => definition,
    })
}

fn is_test(attribute: &str) -> bool {
    let compact: String = attribute.split_whitespace().collect();
    compact.contains("cfg(test)") || compact.contains("cfg(all(test")
}
