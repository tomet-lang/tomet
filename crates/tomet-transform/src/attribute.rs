//! Directive promotion and Value DSL normalization transformations.

use tomet_ast::{Attribute, Document, Tuple, Value};
use tomet_scalar::Scalar;
use tomet_semantics::AttributeKind;
use tomet_semantics::{ElementKind, classify_attribute_lenient};
use tomet_tree::{attribute_new, for_each_attribute_mut};

/// Promotes a property `prop_key` from a declaration matching `source_filter` into a new top-level
/// declaration `::target_directive_name(val)`, inserting it at `target_index`
/// (or automatically after any `::version` directive, or at position 0).
///
/// If the property is absent, empty, or null, it is simply removed without creating a directive.
/// Returns `true` if a directive was created and inserted.
pub fn promote_prop_to_directive<F>(
    doc: &mut Document,
    mut source_filter: F,
    prop_key: &str,
    target_directive_name: &str,
    target_index: Option<usize>,
) -> bool
where
    F: FnMut(&Attribute) -> bool,
{
    let mut extracted_val = None;
    for_each_attribute_mut(doc, |declaration| {
        if extracted_val.is_some() || !source_filter(declaration) {
            return;
        }
        extracted_val = declaration
            .args
            .as_mut()
            .and_then(|args| args.remove(prop_key));
    });

    let Some(prop_val) = extracted_val else {
        return false;
    };

    let is_empty = match &prop_val {
        tomet_ast::Member::Value(Value::Scalar(Scalar::None)) => true,
        tomet_ast::Member::Value(Value::Scalar(Scalar::Text(s))) => s.trim().is_empty(),
        tomet_ast::Member::Value(Value::Tuple(tuple)) => tuple.is_empty(),
        tomet_ast::Member::Scope(scope) => scope.is_empty(),
        _ => false,
    };

    if is_empty {
        return false;
    }

    let insert_pos = match target_index {
        Some(idx) => idx.min(doc.header.len()),
        None => {
            let version_idx = doc
                .header
                .iter()
                .position(|d| d.name.is_bare_named("version"));
            match version_idx {
                Some(v_idx) => v_idx + 1,
                None => 0,
            }
        }
    };

    let mut new_directive = attribute_new(target_directive_name);
    let args = match prop_val {
        tomet_ast::Member::Value(Value::Tuple(tuple)) => tuple,
        tomet_ast::Member::Value(other) => Tuple::from_unnamed([other]),
        tomet_ast::Member::Scope(scope) => {
            Tuple::try_from_bindings(scope.into_bindings()).expect("scope keys are distinct")
        }
    };
    new_directive.args = Some(args);

    doc.header.insert(insert_pos, new_directive);
    true
}

/// Promotes `::meta`'s `id:` field to a top-level `::id(...)` element, after the `::version` and
/// `::kind` that lead the document.
pub fn promote_meta_id_to_id(doc: &mut Document) -> bool {
    let after_preamble = ["kind", "version"]
        .iter()
        .filter_map(|name| doc.header.iter().position(|d| d.name.is_bare_named(name)))
        .max()
        .map_or(0, |index| index + 1);
    promote_prop_to_directive(
        doc,
        |d| classify_attribute_lenient(d) == ElementKind::Attribute(AttributeKind::Meta),
        "id",
        "id",
        Some(after_preamble),
    )
}

/// Promotes `::meta`'s `type:` field to a top-level `::kind(...)` element.
pub fn promote_meta_type_to_kind(doc: &mut Document) -> bool {
    promote_prop_to_directive(
        doc,
        |d| classify_attribute_lenient(d) == ElementKind::Attribute(AttributeKind::Meta),
        "type",
        "kind",
        None,
    )
}
