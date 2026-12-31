use super::{Context, Definition};
use crate::SymbolKind as Kind;
use tree_sitter::Node;

pub(super) fn define<'t>(cx: &Context<'_, 't>, node: Node<'t>) -> Option<Definition<'t>> {
    let in_class = cx.parent() == Some(Kind::Class);
    let new = |kind, field| {
        let name = node.child_by_field_name(field)?;
        // `type Pair[T] = …` defines `Pair`.
        let plain = cx.text(name).split('[').next()?;
        Some(Definition::new(kind, plain, node).named_at(name))
    };
    let definition = match node.kind() {
        "function_definition" => new(
            if in_class {
                Kind::Method
            } else {
                Kind::Function
            },
            "name",
        )?
        .function(),
        "class_definition" => new(Kind::Class, "name")?,
        "type_alias_statement" => new(Kind::Type, "left")?,
        "assignment" if !cx.is_local() => {
            let target = node
                .child_by_field_name("left")
                .filter(|l| l.kind() == "identifier")?;
            let value = node.child_by_field_name("right");
            let is_constant = !cx.text(target).contains(char::is_lowercase);
            new(Kind::Constant, "left")?
                .head_to(value.map_or(node.end_byte(), |v| v.start_byte()))
                .detail_if(!is_constant || in_class)
        }
        _ => return None,
    };
    let decorated = cx
        .ancestors()
        .next()
        .filter(|p| p.kind() == "decorated_definition");
    Some(match decorated {
        Some(outer) => definition.starting_at(outer),
        None => definition,
    })
}
