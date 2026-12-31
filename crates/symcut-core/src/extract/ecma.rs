//! JavaScript, TypeScript and TSX.

use super::{Context, Definition, definition::body_start, is_closure};
use crate::{Language, SymbolKind as Kind};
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
        "function_declaration" | "generator_function_declaration" | "function_signature" => {
            new(function_kind(cx, cx.field(node, "name")?))?
                .within(outer(cx, node))
                .function()
        }
        "class_declaration" | "abstract_class_declaration" => {
            new(Kind::Class)?.within(outer(cx, node))
        }
        "interface_declaration" => new(Kind::Interface)?.within(outer(cx, node)),
        "enum_declaration" => new(Kind::Enum)?.within(outer(cx, node)),
        "type_alias_declaration" => {
            let value = node.child_by_field_name("value")?;
            let members = value.start_byte();
            new(Kind::Type)?
                .within(outer(cx, node))
                .head_to(if is_record(value) {
                    members
                } else {
                    node.end_byte()
                })
        }
        "internal_module" | "module" => {
            let name = cx.field(node, "name")?.trim_matches(['"', '\'']);
            Definition::new(Kind::Module, name, node).within(outer(cx, node))
        }
        "method_definition" | "method_signature" | "abstract_method_signature" => {
            let member = cx.parent() == Some(Kind::Class) || is_member(cx);
            new(Kind::Method)?.function().detail_if(!member)
        }
        "public_field_definition" | "field_definition" => class_field(cx, node)?,
        "property_signature" | "index_signature" => new(Kind::Field)?.detail_if(!is_member(cx)),
        "enum_assignment" => {
            let value = node.child_by_field_name("value")?;
            new(Kind::Field)?.head_to(value.start_byte())
        }
        "property_identifier" if cx.ancestors().next()?.kind() == "enum_body" => {
            Definition::new(Kind::Field, cx.text(node), node)
        }
        "pair" => {
            let key = node.child_by_field_name("key")?;
            let value = node
                .child_by_field_name("value")
                .filter(|v| is_closure(v.kind()))?;
            Definition::new(Kind::Method, cx.text(key).trim_matches(['"', '\'']), node)
                .named_at(key)
                .head_to(body_start(value))
                .detail_if(true)
        }
        "variable_declarator" => variable(cx, node)?,
        "assignment_expression" if !cx.is_local() => assignment(cx, node)?,
        "export_statement" => export(cx, node)?,
        _ => return None,
    })
}

/// True for the braces in `type Point = { x: number }`, whose members are outlined one by one.
/// Index signatures alone, as in mapped types, say more in one piece.
fn is_record(value: Node<'_>) -> bool {
    let first = value.named_child(0);
    value.kind() == "object_type" && first.is_some_and(|f| f.kind() != "index_signature")
}

/// True right inside an interface or a record type, false in the type of a parameter or field.
fn is_member(cx: &Context<'_, '_>) -> bool {
    let mut around = cx.ancestors();
    let (Some(body), Some(owner)) = (around.next(), around.next()) else {
        return false;
    };
    match owner.kind() {
        "interface_declaration" => true,
        "type_alias_declaration" => is_record(body),
        _ => false,
    }
}

fn function_kind(cx: &Context<'_, '_>, name: &str) -> Kind {
    let may_hold_jsx = matches!(cx.language, Language::Tsx | Language::JavaScript);
    let pascal_case = name.starts_with(char::is_uppercase) && name.contains(char::is_lowercase);
    if may_hold_jsx && pascal_case {
        Kind::Component
    } else {
        Kind::Function
    }
}

/// Includes `export`, `declare` and `const` when they wrap only this node.
fn outer<'t>(cx: &Context<'_, 't>, node: Node<'t>) -> Node<'t> {
    let wraps = |p: &Node<'t>| match p.kind() {
        "export_statement" | "ambient_declaration" => true,
        "lexical_declaration" | "variable_declaration" => p.named_child_count() == 1,
        _ => false,
    };
    cx.ancestors().take_while(wraps).last().unwrap_or(node)
}

fn class_field<'t>(cx: &Context<'_, 't>, node: Node<'t>) -> Option<Definition<'t>> {
    let name = node
        .child_by_field_name("name")
        .or_else(|| node.child_by_field_name("property"))?;
    let value = node.child_by_field_name("value");
    let closure = value.filter(|v| is_closure(v.kind()));
    let kind = if closure.is_some() {
        Kind::Method
    } else {
        Kind::Field
    };
    let field = Definition::new(kind, cx.text(name), node).named_at(name);
    Some(match (closure, value) {
        (Some(closure), _) => field.head_to(body_start(closure)),
        (None, Some(value)) => {
            // Without an annotation, `new Map(…)` is all there is to tell the type.
            let is_annotated = node.child_by_field_name("type").is_some();
            let callee = cx.callee(value).filter(|_| !is_annotated);
            field
                .head_to(value.start_byte())
                .tail(callee.map(|c| format!(" = {c}(…)")).unwrap_or_default())
        }
        (None, None) => field,
    })
}

fn variable<'t>(cx: &Context<'_, 't>, node: Node<'t>) -> Option<Definition<'t>> {
    let target = node
        .child_by_field_name("name")
        .filter(|n| n.kind() == "identifier")?;
    let name = cx.text(target);
    let value = node.child_by_field_name("value");
    let new = |kind| {
        Definition::new(kind, name, node)
            .within(outer(cx, node))
            .named_at(target)
    };
    Some(match value {
        Some(v) if is_closure(v.kind()) => new(function_kind(cx, name))
            .head_to(body_start(v))
            .function(),
        Some(v) if v.kind() == "class" => new(Kind::Class).head_to(body_start(v)),
        _ if cx.is_local() => return None,
        None => new(Kind::Constant),
        Some(v) => {
            let callee = cx.callee(v);
            let is_import = callee.as_deref() == Some("require");
            new(Kind::Constant)
                .head_to(v.start_byte())
                .tail(callee.map(|c| format!(" = {c}(…)")).unwrap_or_default())
                .aliases(inner_name(v).map(|n| cx.text(n).to_owned()))
                .detail_if(is_import)
        }
    })
}

/// `Card` in `memo(function Card() {})`, or the name of a named expression.
fn inner_name(value: Node<'_>) -> Option<Node<'_>> {
    let arguments = value.child_by_field_name("arguments");
    let inner = arguments.and_then(|a| a.named_child(0)).unwrap_or(value);
    let has_own_name = is_closure(inner.kind()) || inner.kind() == "class";
    inner.child_by_field_name("name").filter(|_| has_own_name)
}

/// `exports.load = () => …` and `Thing.prototype.run = function …`.
fn assignment<'t>(cx: &Context<'_, 't>, node: Node<'t>) -> Option<Definition<'t>> {
    let name = node
        .child_by_field_name("left")?
        .child_by_field_name("property")?;
    let value = node
        .child_by_field_name("right")
        .filter(|v| is_closure(v.kind()))?;
    let function = Definition::new(Kind::Function, cx.text(name), node).named_at(name);
    Some(function.head_to(body_start(value)).function())
}

/// Re-exports and nameless defaults. Any other export belongs to its declaration.
fn export<'t>(cx: &Context<'_, 't>, node: Node<'t>) -> Option<Definition<'t>> {
    if node.child_by_field_name("source").is_some() {
        return Some(Definition::new(Kind::Reexport, "", node));
    }
    let value = node.child_by_field_name("value")?;
    let new = |kind| Definition::new(kind, "default", node);
    let definition = match value.kind() {
        // `export default Foo` points at a definition listed elsewhere.
        "identifier" => return None,
        "class" => new(Kind::Class).head_to(body_start(value)),
        kind if is_closure(kind) => new(Kind::Function).head_to(body_start(value)).function(),
        _ => new(Kind::Constant).head_to(value.start_byte()).tail(
            cx.callee(value)
                .map(|c| format!(" {c}(…)"))
                .unwrap_or_default(),
        ),
    };
    Some(match inner_name(value) {
        Some(name) => definition
            .aliases([cx.text(name).to_owned()])
            .named_at(name),
        None => definition,
    })
}
