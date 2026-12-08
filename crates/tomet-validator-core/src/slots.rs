//! Type slots (`<$uuid(default: auto)>`): where they may be written, and whether each is a type.
//!
//! A type slot is the blueprint's: it says what goes there and where the value comes from, and a
//! document made from the blueprint has none. So one in any other document is an error, and one
//! in a blueprint is held to what it says -- the type it is written as has to be a type, and a
//! `default` written out has to be of that type -- before `tomet new` meets it.
//!
//! The slot is read as a blueprint's reader would read it but without the blueprint's
//! surroundings: nothing is evaluated against a vault, a variable or a macro. A slot that takes
//! anything from outside the text it is written in is judged when it is filled, where those are
//! known, and not here.

use std::collections::HashMap;

use tomet_ast::{Document, TypeSlot};
use tomet_expr::{DocRef, EvalContext, EvalValue, NoResolver, OwnNames, evaluate_type};
use tomet_scalar::Scalar;
use tomet_semantics_core::admits_default;

use crate::Diagnostic;

/// Reports every type slot of `doc` that is not where it may be or is not a type: outside a
/// blueprint, all of them; inside one, the slots whose type does not evaluate or whose written
/// `default` is not of the type.
pub fn check_type_slots(doc: &Document, errors: &mut Vec<Diagnostic>) {
    let blueprint = tomet_attribute::is_blueprint(doc);
    tomet_tree::for_each_type_slot(doc, |slot| {
        if !blueprint {
            errors.push(Diagnostic::TypeSlotOutsideBlueprint {
                slot: slot.to_string(),
                span: slot.span,
            });
        } else if let Some(reason) = problem_with(slot) {
            errors.push(Diagnostic::InvalidTypeSlot {
                slot: slot.to_string(),
                reason,
                span: slot.span,
            });
        }
    });
}

/// Reports every type slot in a non-blueprint `.ctmt` file as [`Diagnostic::TypeSlotOutsideBlueprint`].
pub fn check_ctmt_type_slots(doc: &Document<tomet_ast::Scope>, errors: &mut Vec<Diagnostic>) {
    let mut report = |slot: &TypeSlot| {
        errors.push(Diagnostic::TypeSlotOutsideBlueprint {
            slot: slot.to_string(),
            span: slot.span,
        });
    };
    for decl in &doc.header {
        tomet_tree::for_each_type_slot_in_attribute(decl, &mut report);
    }
    visit_type_slots_in_bindings(doc.body.bindings(), &mut report);
}

fn visit_type_slots_in_bindings(
    bindings: &tomet_ast::Bindings,
    report: &mut impl FnMut(&TypeSlot),
) {
    for (key, member) in bindings.entries() {
        if let Some(slot) = key.as_type_slot() {
            report(slot);
        }
        match member {
            tomet_ast::Member::Value(value) => {
                tomet_tree::for_each_type_slot_in_value(value, &mut *report);
            }
            tomet_ast::Member::Scope(scope) => {
                visit_type_slots_in_bindings(scope.bindings(), report);
            }
        }
    }
}

/// What is wrong with the type `slot` is written as, or `None` when nothing is, or when it cannot
/// be told from the text alone.
fn problem_with(slot: &TypeSlot) -> Option<String> {
    if !tomet_expr::reaches_outside(&slot.expr, &OwnNames::default()).is_empty() {
        return None;
    }
    let cx = EvalContext {
        resolver: &NoResolver,
        self_doc: DocRef(String::new()),
        macros: &HashMap::new(),
        var: &EvalValue::Scalar(Scalar::None),
        var_unset: &[],
        includes: &[],
        heading_level: 0,
        notes: Default::default(),
    };
    match evaluate_type(&slot.expr, &cx) {
        Err(error) => Some(error.to_string()),
        Ok(ty) => admits_default(&ty)
            .err()
            .map(|mismatch| format!("`default`: {mismatch}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn list_seats_in_blueprints_accept_list_defaults() {
        for src in [
            "::kind(blueprint)\n\n<$list(string, default: (\"a\", \"b\"))>\n",
            "::kind(blueprint)\n\n<$list(string, default: ())>\n",
            "::kind(blueprint)\n\n<$list(string, default: (\"a\",))>\n",
            "::kind(blueprint)\n\n<$list(string, default: (\"a\"))>\n",
        ] {
            let file = tomet_ast_parser::parse_document(src).unwrap();
            let mut errors = Vec::new();
            check_type_slots(&file, &mut errors);
            assert!(errors.is_empty(), "{src}: {errors:?}");
        }

        let bad_src = "::kind(blueprint)\n\n<$list(int, default: (1, \"b\"))>\n";
        let file = tomet_ast_parser::parse_document(bad_src).unwrap();
        let mut errors = Vec::new();
        check_type_slots(&file, &mut errors);
        assert!(
            !errors.is_empty(),
            "expected mismatch error for string in int list default"
        );
    }
}
