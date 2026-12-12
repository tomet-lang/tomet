//! Structural in-place AST transformations.

pub use tomet_query::structural::{
    StructuralMatch, StructuralQuery, count_structural_matches, matches_query,
};

use tomet_ast::{Document, Name, Tuple, Value};
use tomet_scalar::Scalar;
use tomet_semantics::Bindings;
use tomet_tree::{for_each_attribute_mut, for_each_element_mut};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StructuralAction {
    RenameTag { from: String, to: String },
    RenameKey { old_key: String, new_key: String },
    ReplaceValue { key: String, new_value: String },
}

/// Applies a structural refactoring action to all matching elements in `doc`.
/// Returns the number of transformations applied.
///
/// A kind is what a name resolves to against `bindings` (the names `doc` has in scope, as whoever
/// loaded it bound them): `RenameTag { from: "node-graph.node", .. }` renames `@ng.node` under
/// `::use(node-graph, as: ng)`, and leaves the alias the document writes in place.
pub fn apply_structural_action(
    doc: &mut Document,
    bindings: &Bindings,
    action: &StructuralAction,
) -> usize {
    let mut count = 0;
    for_each_element_mut(doc, |el| {
        let kind = bindings.classify_lenient(&el.name);
        let groups = [el.data.args.as_mut(), el.data.meta.as_mut()];
        count += apply_to(action, kind.as_str(), Some(&mut el.name), groups);
    });
    for_each_attribute_mut(doc, |declaration| {
        let kind = bindings.classify_attribute_lenient(&declaration.name);
        count += apply_to(
            action,
            kind.as_str(),
            Some(&mut declaration.name),
            [declaration.args.as_mut()],
        );
    });
    count
}

/// `action` applied to one node: its `kind` (for `RenameTag`), its `name` if
/// it has one to rename, and its `data`. Returns how many transformations it
/// made (0 or 1).
/// Applies `action` to a node of `kind`: to its name, or to the `key: value` pairs of its groups
/// (`(args)`, and `{meta}` for a node that has one).
fn apply_to<'a>(
    action: &StructuralAction,
    kind: &str,
    name: Option<&mut Name>,
    groups: impl IntoIterator<Item = Option<&'a mut Tuple>>,
) -> usize {
    let groups = groups.into_iter().flatten();
    match action {
        StructuralAction::RenameTag { from, to } => {
            if kind.eq_ignore_ascii_case(from) {
                // Renaming replaces the local half and leaves any
                // namespace in place: `deck.bookmark` renamed to `card`
                // becomes `deck.card`, not `card`.
                if let Some(name) = name {
                    name.name = to.clone();
                }
                1
            } else {
                0
            }
        }
        StructuralAction::RenameKey { old_key, new_key } => {
            // A key is held once: where `new_key` is already taken, the entry keeps its key.
            let mut changed = false;
            for group in groups {
                changed |= group.rename(old_key, new_key).unwrap_or(false);
            }
            usize::from(changed)
        }
        StructuralAction::ReplaceValue { key, new_value } => {
            let mut changed = false;
            for group in groups {
                for (k, value) in group.named_mut() {
                    if k == key {
                        *value = Value::Scalar(Scalar::Text(new_value.clone()));
                        changed = true;
                    }
                }
            }
            usize::from(changed)
        }
    }
}
