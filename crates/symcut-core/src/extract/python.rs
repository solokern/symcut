use super::{Context, Definition};
use crate::SymbolKind as Kind;
use tree_sitter::Node;

pub(super) fn define<'t>(
    cx: &Context<'_, 't>,
    node: Node<'t>,
    kind: &str,
) -> Option<Definition<'t>> {
    let in_class = cx.parent() == Some(Kind::Class);
    let new = |kind, field| {
        let name = node.child_by_field_name(field)?;
        // `type Pair[T] = …` defines `Pair`.
        let plain = cx.text(name).split('[').next()?;
        Some(Definition::new(kind, plain, node).named_at(name))
    };
    Some(match kind {
        "function_definition" => {
            let kind = if in_class {
                Kind::Method
            } else {
                Kind::Function
            };
            new(kind, "name")?.function()
        }
        "class_definition" => new(Kind::Class, "name")?,
        "type_alias_statement" => new(Kind::Type, "left")?,
        "assignment" if !cx.is_local() => assignment(cx, node, in_class)?,
        _ => return None,
    })
}

/// Assignments in a class are its data model. Elsewhere only constants are outlined.
fn assignment<'t>(cx: &Context<'_, 't>, node: Node<'t>, in_class: bool) -> Option<Definition<'t>> {
    let target = node
        .child_by_field_name("left")
        .filter(|left| left.kind() == "identifier")?;
    let name = cx.text(target);
    let value = node.child_by_field_name("right");
    let kind = if in_class {
        Kind::Field
    } else {
        Kind::Constant
    };
    let definition = Definition::new(kind, name, node)
        .named_at(target)
        .head_to(value.map_or(node.end_byte(), |v| v.start_byte()));
    if !in_class {
        return Some(definition.detail_if(name.contains(char::is_lowercase)));
    }
    // `title = models.CharField(…)` has no annotation, but its callee says as much.
    let is_annotated = node.child_by_field_name("type").is_some();
    let callee = value.filter(|_| !is_annotated).and_then(|v| cx.callee(v));
    Some(
        definition
            .tail(callee.map(|c| format!(" = {c}(…)")).unwrap_or_default())
            .detail_if(name.starts_with("__")),
    )
}
