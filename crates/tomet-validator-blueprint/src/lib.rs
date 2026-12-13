//! Blueprint structural validation against a target document.
//!
//! Extracts structural schemas (required meta keys, required sections, and section-level
//! `::rule` constraints) from `.tmt` blueprint documents (`::kind(blueprint)`), as well as
//! [`CtmtBlueprintSchema`] schemas (header attributes, fixed/dynamic map keys, [`SlotSpec`]
//! type constraints, constructors, and `enum(...)` unions) from `.blueprint.ctmt` documents,
//! and validates target documents for conformance.

pub mod ctmt;
pub mod slot;

pub use ctmt::{
    CtmtBlueprintSchema, HeaderAttrSchema, MapEntrySchema, MapSchema, MemberSchema, TupleSchema,
    ValueSchema, extract_ctmt_blueprint_schema, validate_ctmt_against_blueprint,
    validate_ctmt_against_schema, validate_ctmt_blueprint,
};
pub use slot::{EnumVariant, SlotSpec, SlotType};

use std::collections::{HashMap, HashSet};

use tomet_ast::{Block, Connect, Document, ElementView, Expr, ExprKind, Inline, Section, Value};
use tomet_expr::OwnNames;
use tomet_scalar::Scalar;
use tomet_semantics::AttributeKind;
use tomet_semantics::{Bindings, ElementKind, classify_attribute_lenient, classify_std_lenient};
use tomet_span::Span;
use tomet_tree::{ValueExt, for_each_top_level_element};
use tomet_type::Type;
use tomet_validator_core::Diagnostic;
use tomet_validator_rule::{RuleArgs, check_descendants_against_rule, decode_rule_args};

/// A required `::meta` or `::id` key extracted from a blueprint, with an optional expected [`Type`]
/// or decoded [`SlotSpec`].
#[derive(Debug, Clone, PartialEq)]
pub struct RequiredMetaKey {
    pub key: String,
    pub span: Span,
    pub expected_type: Option<Type>,
    pub expected_slot: Option<SlotSpec>,
}

/// Structural requirement extracted from a blueprint.
#[derive(Debug, Clone, PartialEq)]
pub struct BlueprintSchema {
    pub target_kind: String,
    /// Local type definitions declared via `::type(...)` in the blueprint header.
    pub types: HashMap<String, MemberSchema>,
    /// The `::meta` keys the blueprint declares, and `id` when it declares `::id(...)`: the
    /// document's identity is required, though it is not written in `::meta`.
    pub required_meta_keys: Vec<RequiredMetaKey>,
    pub required_sections: Vec<RequiredSection>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct RequiredSection {
    pub title: String,
    pub id: Option<String>,
    pub span: Span,
    /// `::rule(...)` constraints attached to this section in the blueprint.
    pub rules: Vec<RuleArgs>,
}

fn find_type_slot(val: &Value) -> Option<&tomet_ast::TypeSlot> {
    match val {
        Value::TypeSlot(seat) => Some(seat),
        _ => None,
    }
}

fn evaluate_type_slot(seat: &tomet_ast::TypeSlot) -> Option<Type> {
    let cx = tomet_expr::EvalContext {
        resolver: &tomet_expr::NoResolver,
        self_doc: tomet_expr::DocRef(String::new()),
        macros: &HashMap::new(),
        var: &tomet_expr::EvalValue::Scalar(tomet_scalar::Scalar::None),
        var_unset: &[],
        includes: &[],
        heading_level: 0,
        notes: Default::default(),
    };
    tomet_expr::evaluate_type(&seat.expr, &cx).ok()
}

fn is_tmt_blueprint(doc: &Document) -> bool {
    doc.header.iter().any(|decl| match classify_attribute_lenient(decl) {
        ElementKind::Attribute(AttributeKind::Blueprint) => true,
        ElementKind::Attribute(AttributeKind::Kind) => decl
            .args
            .as_ref()
            .and_then(|args| args.nth_unnamed(0))
            .and_then(ValueExt::as_str)
            == Some("blueprint"),
        _ => false,
    })
}

fn uses_blueprint_slot_features(expr: &Expr, local_types: &HashSet<String>) -> bool {
    match &expr.kind {
        ExprKind::Identifier(name) => local_types.contains(name) || name == "enum",
        ExprKind::Member { .. } | ExprKind::Seq(_) => true,
        ExprKind::Group(inner) => {
            matches!(&inner.kind, ExprKind::NamedArg { .. })
                || uses_blueprint_slot_features(inner, local_types)
        }
        ExprKind::NamedArg { name, .. } => name == "optional",
        ExprKind::Call { callee, args } => {
            uses_blueprint_slot_features(callee, local_types)
                || args
                    .iter()
                    .any(|arg| uses_blueprint_slot_features(arg, local_types))
        }
        _ => false,
    }
}

/// Validates a `.blueprint.tmt` document's `::type(...)` definitions (collision, duplicate, kind,
/// finite-instance, and constructor binding checks) and any type slots referencing local types or
/// blueprint-only slot constructs (`enum(...)`, `optional: ...`, constructors, tuples).
///
/// Returns an empty vector if `blueprint` is not a blueprint document.
pub fn validate_tmt_blueprint(blueprint: &Document, bindings: &Bindings) -> Vec<Diagnostic> {
    if !is_tmt_blueprint(blueprint) {
        return Vec::new();
    }

    let mut errors = Vec::new();
    let header_types = ctmt::extract_header_types(&blueprint.header, &mut errors);

    for (name, _) in &header_types.order {
        if let Some(member) = header_types.types.get(name) {
            ctmt::check_member_schema_bindings(member, bindings, &mut errors);
        }
    }

    let type_decl_spans: Vec<Span> = blueprint
        .header
        .iter()
        .filter(|decl| {
            classify_attribute_lenient(decl) == ElementKind::Attribute(AttributeKind::Type)
        })
        .map(|decl| decl.span)
        .collect();

    tomet_tree::for_each_type_slot(blueprint, |slot| {
        if type_decl_spans
            .iter()
            .any(|s| slot.span.start >= s.start && slot.span.end <= s.end)
        {
            return;
        }
        if !tomet_expr::reaches_outside(&slot.expr, &OwnNames::default()).is_empty() {
            return;
        }
        if !uses_blueprint_slot_features(&slot.expr, &header_types.known_names) {
            return;
        }
        match SlotSpec::from_type_slot_in(slot, &header_types.known_names) {
            Ok(spec) => {
                ctmt::check_slot_kinds(
                    &spec,
                    &header_types.kinds,
                    false,
                    "a document type slot",
                    &mut errors,
                );
                ctmt::check_slot_bindings(&spec, bindings, &mut errors);
            }
            Err(reason) => {
                errors.push(Diagnostic::InvalidTypeSlot {
                    slot: slot.to_string(),
                    reason,
                    span: slot.span,
                });
            }
        }
    });

    errors
}

/// Extracts the [`BlueprintSchema`] requirements from a blueprint document.
pub fn extract_blueprint_schema(blueprint: &Document) -> Option<BlueprintSchema> {
    let mut target_kind = "unknown".to_string();
    let mut required_meta_keys = Vec::new();
    let mut required_sections = Vec::new();
    let mut found_blueprint = false;

    for declaration in &blueprint.header {
        if classify_attribute_lenient(declaration)
            == ElementKind::Attribute(AttributeKind::Blueprint)
        {
            found_blueprint = true;
            if let Some(args) = &declaration.args
                && let Some(target) = args
                    .get("target")
                    .or_else(|| args.get("kind"))
                    .or_else(|| args.nth_unnamed(0))
                && let Some(s) = target.as_str()
            {
                target_kind = s.to_string();
            }
        }
    }

    if !found_blueprint {
        return None;
    }

    let mut ignored = Vec::new();
    let header_types = ctmt::extract_header_types(&blueprint.header, &mut ignored);

    for declaration in &blueprint.header {
        let span = declaration.span;
        match classify_attribute_lenient(declaration) {
            ElementKind::Attribute(AttributeKind::Id) => {
                let norm_args = tomet_semantics::attribute_args_view(declaration);
                let seat = norm_args
                    .as_ref()
                    .and_then(|args| args.get("id"))
                    .and_then(find_type_slot);
                let expected_slot = seat
                    .and_then(|s| SlotSpec::from_type_slot_in(s, &header_types.known_names).ok());
                let expected_type = expected_slot
                    .as_ref()
                    .and_then(|spec| match &spec.ty {
                        SlotType::Builtin(ty) => Some(ty.clone()),
                        _ => None,
                    })
                    .or_else(|| seat.and_then(evaluate_type_slot));
                required_meta_keys.push(RequiredMetaKey {
                    key: "id".to_string(),
                    span,
                    expected_type,
                    expected_slot,
                });
            }
            ElementKind::Attribute(AttributeKind::Meta) => {
                if let Some(Value::Tuple(entries)) =
                    tomet_semantics::data::attribute_entries(declaration)
                {
                    for (k, member) in entries.bindings().named() {
                        let seat = member.as_value().and_then(find_type_slot);
                        let expected_slot = seat.and_then(|s| {
                            SlotSpec::from_type_slot_in(s, &header_types.known_names).ok()
                        });
                        let expected_type = expected_slot
                            .as_ref()
                            .and_then(|spec| match &spec.ty {
                                SlotType::Builtin(ty) => Some(ty.clone()),
                                _ => None,
                            })
                            .or_else(|| seat.and_then(evaluate_type_slot));
                        required_meta_keys.push(RequiredMetaKey {
                            key: k.to_string(),
                            span,
                            expected_type,
                            expected_slot,
                        });
                    }
                }
            }
            _ => {}
        }
    }
    for_each_top_level_element(blueprint, |el| {
        let view = el.as_view();
        if classify_std_lenient(view) == ElementKind::Heading {
            let id = el.id.as_ref().map(|id| id.0.clone());
            let title = extract_element_title(view);
            let rules = extract_connect_rules(&el.connects);
            if id.is_some() || !title.is_empty() {
                required_sections.push(RequiredSection {
                    title,
                    id,
                    span: el.span,
                    rules,
                });
            }
        }
    });

    walk_blueprint_sections(&blueprint.body, &mut required_sections);

    Some(BlueprintSchema {
        target_kind,
        types: header_types.types,
        required_meta_keys,
        required_sections,
    })
}

/// Validates `doc` against `blueprint` using standard bindings.
pub fn validate_against_blueprint(doc: &Document, blueprint: &Document) -> Vec<Diagnostic> {
    validate_against_blueprint_with(doc, blueprint, &Bindings::default())
}

/// Validates `doc` against `blueprint` with explicit vocabulary `bindings`.
pub fn validate_against_blueprint_with(
    doc: &Document,
    blueprint: &Document,
    bindings: &Bindings,
) -> Vec<Diagnostic> {
    let Some(schema) = extract_blueprint_schema(blueprint) else {
        return Vec::new();
    };
    validate_against_schema(doc, &schema, bindings)
}

/// Validates `doc` against an extracted [`BlueprintSchema`].
pub fn validate_against_schema(
    doc: &Document,
    schema: &BlueprintSchema,
    bindings: &Bindings,
) -> Vec<Diagnostic> {
    let mut errors = Vec::new();
    let doc_span = doc.span;

    // 1. Verify required ::meta keys and ::id
    let mut doc_fields: HashMap<String, (Option<Value>, Span)> = HashMap::new();
    let mut doc_meta_span = doc_span;

    for declaration in &doc.header {
        match classify_attribute_lenient(declaration) {
            ElementKind::Attribute(AttributeKind::Id) => {
                let norm_args = tomet_semantics::attribute_args_view(declaration);
                let val = norm_args.as_ref().and_then(|args| args.get("id")).cloned();
                doc_fields.insert("id".to_string(), (val, declaration.span));
            }
            ElementKind::Attribute(AttributeKind::Meta) => {
                doc_meta_span = declaration.span;
                if let Some(Value::Tuple(entries)) =
                    tomet_semantics::data::attribute_entries(declaration)
                {
                    for (k, member) in entries.into_parts().1.into_entries() {
                        if let Some(name) = k.as_name() {
                            doc_fields
                                .insert(name.to_string(), (member.into_value(), declaration.span));
                        }
                    }
                }
            }
            _ => {}
        }
    }

    for req in &schema.required_meta_keys {
        match doc_fields.get(&req.key) {
            None => {
                errors.push(Diagnostic::MissingRequiredMetaKey {
                    key: req.key.clone(),
                    kind: schema.target_kind.clone(),
                    span: doc_meta_span,
                });
            }
            Some((val_opt, field_span)) => {
                let default_none = Value::Scalar(Scalar::None);
                let val = val_opt.as_ref().unwrap_or(&default_none);
                if !tomet_semantics_core::is_placeholder(val) {
                    if let Some(ty) = &req.expected_type {
                        let conforms = if let Some(spec) = tomet_id::IdSpec::new(ty) {
                            val.as_scalar()
                                .and_then(|s| s.text())
                                .is_some_and(|text| spec.accepts(&text))
                        } else {
                            tomet_semantics_core::admits(ty, val).is_ok()
                        };
                        if !conforms {
                            errors.push(Diagnostic::InvalidFieldValue {
                                field: req.key.clone(),
                                field_type: ty.to_string(),
                                value: tomet_validator_core::diagnostic::written_value(val),
                                span: *field_span,
                            });
                        }
                    } else if let Some(spec) = &req.expected_slot
                        && !ctmt::value_matches_slot_in(val, spec, &schema.types, bindings)
                    {
                        errors.push(Diagnostic::InvalidFieldValue {
                            field: req.key.clone(),
                            field_type: spec.ty.to_string(),
                            value: tomet_validator_core::diagnostic::written_value(val),
                            span: *field_span,
                        });
                    }
                }
            }
        }
    }

    // 2. Verify required sections and apply section-level rules
    let mut doc_sections: Vec<&Section> = Vec::new();
    collect_doc_sections(&doc.body, &mut doc_sections);

    for req_sec in &schema.required_sections {
        let matching_sec = doc_sections.iter().find(|sec| {
            let d_id = section_id(sec);
            let d_title = extract_section_title(&sec.title);
            if let (Some(req_id), Some(d_id)) = (&req_sec.id, d_id) {
                req_id == &d_id
            } else if req_sec.id.is_none() {
                d_title.trim() == req_sec.title.trim()
            } else {
                false
            }
        });

        match matching_sec {
            Some(sec) => {
                // Apply rules declared on the blueprint section to the matched section
                for rule_args in &req_sec.rules {
                    check_descendants_against_rule(
                        rule_args,
                        req_sec.span,
                        bindings,
                        &mut errors,
                        |direct, f| {
                            tomet_tree::for_each_descendant_in_blocks(&sec.blocks, direct, f);
                        },
                    );
                }
            }
            None => {
                errors.push(Diagnostic::MissingRequiredSection {
                    title: req_sec.title.clone(),
                    id: req_sec.id.clone(),
                    kind: schema.target_kind.clone(),
                    span: doc_span,
                });
            }
        }
    }

    errors
}

fn extract_connect_rules(connects: &[Connect]) -> Vec<RuleArgs> {
    let mut rules = Vec::new();
    for conn in connects {
        if conn.name.is_bare_named("rule")
            && let Some(args) = decode_rule_args(conn)
        {
            rules.push(args);
        }
    }
    rules
}

fn extract_element_title(el: ElementView<'_>) -> String {
    let mut title = String::new();
    if let Some(blocks) = el.content {
        for block in blocks {
            if let Block::Paragraph(p) = block {
                for inline in &p.content {
                    if let Inline::Text(t) = inline {
                        title.push_str(&t.value)
                    }
                }
            }
        }
    }
    title
}

fn section_id(sec: &Section) -> Option<String> {
    sec.id.as_ref().map(|id| id.0.clone())
}

fn extract_section_title(title_inlines: &[Inline]) -> String {
    let mut title = String::new();
    for inline in title_inlines {
        if let Inline::Text(t) = inline {
            title.push_str(&t.value);
        }
    }
    title
}

fn walk_blueprint_sections(blocks: &[Block], required_sections: &mut Vec<RequiredSection>) {
    for block in blocks {
        if let Block::Section(sec) = block {
            let id = section_id(sec);
            let title = extract_section_title(&sec.title);
            let rules = extract_connect_rules(&sec.connects);
            if id.is_some() || !title.is_empty() {
                required_sections.push(RequiredSection {
                    title,
                    id,
                    span: sec.span,
                    rules,
                });
            }
            walk_blueprint_sections(&sec.blocks, required_sections);
        }
    }
}

fn collect_doc_sections<'a>(blocks: &'a [Block], doc_sections: &mut Vec<&'a Section>) {
    for block in blocks {
        if let Block::Section(sec) = block {
            doc_sections.push(sec);
            collect_doc_sections(&sec.blocks, doc_sections);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(src: &str) -> Document {
        tomet_ast_parser::parse_document(src).unwrap()
    }

    #[test]
    fn a_plain_kind_document_is_not_a_blueprint() {
        let doc = tomet_ast_parser::parse_document(
            "::kind(daily-note)\n::id(doc-1)\n\n=[ Plan ] {id: plan}\n",
        )
        .unwrap();
        assert!(
            extract_blueprint_schema(&doc).is_none(),
            "a document with a kind but no `::blueprint` must not read as a schema"
        );
    }

    #[test]
    fn a_blueprint_still_extracts_its_schema() {
        let doc = tomet_ast_parser::parse_document(
            "::kind(blueprint)\n::blueprint(daily-note)\n\n=[ Plan ] {id: plan}\n",
        )
        .unwrap();
        assert!(
            extract_blueprint_schema(&doc).is_some(),
            "the decided shape must still be recognised"
        );
    }

    #[test]
    fn validates_matching_document_successfully() {
        let blueprint = parse(
            "::blueprint(daily-note)\n::id($uuid())\n::meta(\n  date: $date()\n)\n\n=[ Plan ] {id: plan}\n\n=[ Review ] {id: review}\n",
        );
        let doc = parse(
            "::kind(daily-note)\n::id(doc-123)\n::meta(\n  date: 2026-09-01\n)\n\n=[ Plan ] {id: plan}\n- ( ) My task\n\n=[ Review ] {id: review}\nGood day.\n",
        );

        let errors = validate_against_blueprint(&doc, &blueprint);
        assert!(errors.is_empty(), "expected no errors, got: {errors:?}");
    }

    #[test]
    fn a_blueprint_with_an_id_requires_the_document_to_declare_one() {
        let blueprint = parse("::blueprint(daily-note)\n::id($uuid())\n\n=[ Plan ]#(plan)\n");
        let without = parse("::kind(daily-note)\n\n=[ Plan ]#(plan)\n");
        let errors = validate_against_blueprint(&without, &blueprint);
        assert!(
            matches!(
                errors.as_slice(),
                [Diagnostic::MissingRequiredMetaKey { key, .. }] if key == "id"
            ),
            "{errors:?}"
        );

        let with = parse("::kind(daily-note)\n::id(doc-1)\n\n=[ Plan ]#(plan)\n");
        assert!(validate_against_blueprint(&with, &blueprint).is_empty());
    }

    #[test]
    fn reports_missing_meta_key_and_missing_section() {
        let blueprint = parse(
            "::blueprint(daily-note)\n::id($uuid())\n::meta(\n  date: $date()\n)\n\n=[ Plan ]#(plan)\n\n=[ Review ]#(review)\n",
        );
        let doc = parse("::kind(daily-note)\n::id(doc-123)\n\n=[ Plan ]#(plan)\n- ( ) My task\n");

        let errors = validate_against_blueprint(&doc, &blueprint);
        assert_eq!(errors.len(), 2);
        assert!(matches!(
            &errors[0],
            Diagnostic::MissingRequiredMetaKey { key, kind, .. } if key == "date" && kind == "daily-note"
        ));
        assert!(matches!(
            &errors[1],
            Diagnostic::MissingRequiredSection { title, id, kind, .. } if title == "Review" && id.as_deref() == Some("review") && kind == "daily-note"
        ));
    }

    #[test]
    fn enforces_blueprint_section_rule_constraint() {
        let blueprint =
            parse("::blueprint(task-list)\n\n=[ Tasks ]#(tasks)::rule(allow: (task))\n");
        // doc has a section with a heading that is not allowed
        let doc_bad =
            parse("::kind(task-list)\n\n=[ Tasks ]#(tasks)\n@heading[ Not allowed here ]\n");
        let errors = validate_against_blueprint(&doc_bad, &blueprint);
        assert_eq!(errors.len(), 1);
        assert!(matches!(
            &errors[0],
            Diagnostic::DisallowedByRule { name, .. } if name == "heading"
        ));

        // doc with only allowed elements
        let doc_good = parse("::kind(task-list)\n\n=[ Tasks ]#(tasks)\n@task[ Do something ]\n");
        let errors_good = validate_against_blueprint(&doc_good, &blueprint);
        assert!(
            errors_good.is_empty(),
            "expected no errors, got: {errors_good:?}"
        );
    }

    #[test]
    fn schema_extracts_expected_types_from_type_slots() {
        let blueprint = parse(
            "::blueprint(task)\n::id(<$uuid(default: auto)>)\n::meta(count: <$int>, tag: raw)\n\n=[ Body ]\n",
        );
        let schema = extract_blueprint_schema(&blueprint).expect("schema");
        assert_eq!(schema.target_kind, "task");
        assert_eq!(schema.required_meta_keys.len(), 3);
        assert_eq!(schema.required_meta_keys[0].key, "id");
        assert_eq!(
            schema.required_meta_keys[0].expected_type,
            Some("uuid(default: auto)".parse().unwrap())
        );
        assert_eq!(schema.required_meta_keys[1].key, "count");
        assert_eq!(
            schema.required_meta_keys[1].expected_type,
            Some("int".parse().unwrap())
        );
        assert_eq!(schema.required_meta_keys[2].key, "tag");
        assert_eq!(schema.required_meta_keys[2].expected_type, None);
    }

    #[test]
    fn validates_document_conforming_to_blueprint_types() {
        let blueprint = parse(
            "::blueprint(task)\n::id(<$uuid(default: auto)>)\n::meta(count: <$int>)\n\n=[ Body ]\n",
        );
        let doc = parse(
            "::kind(task)\n::id(123e4567-e89b-12d3-a456-426614174000)\n::meta(count: 42)\n\n=[ Body ]\n",
        );
        let errors = validate_against_blueprint(&doc, &blueprint);
        assert!(errors.is_empty(), "expected no errors, got: {errors:?}");
    }

    #[test]
    fn reports_invalid_field_value_on_id() {
        let blueprint = parse("::blueprint(task)\n::id(<$uuid>)\n\n=[ Body ]\n");
        let doc = parse("::kind(task)\n::id(not-a-uuid)\n\n=[ Body ]\n");
        let errors = validate_against_blueprint(&doc, &blueprint);
        assert_eq!(errors.len(), 1, "{errors:?}");
        assert!(
            matches!(
                &errors[0],
                Diagnostic::InvalidFieldValue { field, field_type, value, .. }
                if field == "id" && field_type == "uuid" && value == "not-a-uuid"
            ),
            "{errors:?}"
        );
    }

    #[test]
    fn reports_invalid_field_value_on_meta() {
        let blueprint = parse("::blueprint(task)\n::meta(count: <$int>)\n\n=[ Body ]\n");
        let doc = parse("::kind(task)\n::meta(count: \"not-an-int\")\n\n=[ Body ]\n");
        let errors = validate_against_blueprint(&doc, &blueprint);
        assert_eq!(errors.len(), 1, "{errors:?}");
        assert!(
            matches!(
                &errors[0],
                Diagnostic::InvalidFieldValue { field, field_type, value, .. }
                if field == "count" && field_type == "int" && value == "not-an-int"
            ),
            "{errors:?}"
        );
    }

    #[test]
    fn reports_missing_id_and_meta_key_with_type_slots() {
        let blueprint =
            parse("::blueprint(task)\n::id(<$uuid>)\n::meta(count: <$int>)\n\n=[ Body ]\n");
        let doc = parse("::kind(task)\n\n=[ Body ]\n");
        let errors = validate_against_blueprint(&doc, &blueprint);
        assert_eq!(errors.len(), 2, "{errors:?}");
        assert!(
            matches!(&errors[0], Diagnostic::MissingRequiredMetaKey { key, .. } if key == "id"),
            "{errors:?}"
        );
        assert!(
            matches!(&errors[1], Diagnostic::MissingRequiredMetaKey { key, .. } if key == "count"),
            "{errors:?}"
        );
    }

    #[test]
    fn placeholders_in_document_are_not_flagged_as_invalid_field_value() {
        let blueprint = parse("::blueprint(task)\n::id(<$uuid>)\n\n=[ Body ]\n");
        let doc = parse("::kind(task)\n::id(<$uuid>)\n\n=[ Body ]\n");
        let errors = validate_against_blueprint(&doc, &blueprint);
        assert!(errors.is_empty(), "expected no errors, got: {errors:?}");
    }

    #[test]
    fn tmt_blueprint_with_local_type_declarations_validates_self_and_target() {
        let blueprint = parse(
            r#"::kind(blueprint)
::blueprint(note)
::type(
  status: <$enum("draft", "done")>
  scores: <$list(int)>
)
::meta(status: <$status>, scores: <$scores>)

=[ Body ]
"#,
        );
        let bp_errors = validate_tmt_blueprint(&blueprint, &Bindings::default());
        assert!(bp_errors.is_empty(), "blueprint errors: {bp_errors:?}");

        let ok = parse(
            r#"::kind(note)
::meta(status: "done", scores: (1, 2))

=[ Body ]
"#,
        );
        let errs = validate_against_blueprint(&ok, &blueprint);
        assert!(errs.is_empty(), "expected no errors, got: {errs:?}");

        let bad = parse(
            r#"::kind(note)
::meta(status: "archived", scores: (1, "bad"))

=[ Body ]
"#,
        );
        let errs = validate_against_blueprint(&bad, &blueprint);
        assert_eq!(errs.len(), 2, "{errs:?}");
        assert!(matches!(
            &errs[0],
            Diagnostic::InvalidFieldValue { field, .. } if field == "status"
        ));
        assert!(matches!(
            &errs[1],
            Diagnostic::InvalidFieldValue { field, .. } if field == "scores"
        ));
    }

    #[test]
    fn tmt_blueprint_rejects_bad_type_definitions() {
        for (label, src) in [
            (
                "builtin collision",
                "::kind(blueprint)\n::blueprint(note)\n::type(string: <$int>)\n",
            ),
            (
                "duplicate type",
                "::kind(blueprint)\n::blueprint(note)\n::type(t: <$string>)\n::type(t: <$int>)\n",
            ),
            (
                "uninhabited cycle",
                "::kind(blueprint)\n::blueprint(note)\n::type(a: <$a>)\n",
            ),
            (
                "scope type in list",
                "::kind(blueprint)\n::blueprint(note)\n::type(dir { x: <$string> }, bad: <$list(dir)>)\n",
            ),
        ] {
            let blueprint = parse(src);
            let errs = validate_tmt_blueprint(&blueprint, &Bindings::default());
            assert!(!errs.is_empty(), "{label}: expected errors, got none");
        }
    }
}
