//! Schema extraction and validation for cotomet blueprints (`.blueprint.ctmt`).
//!
//! A `.blueprint.ctmt` document is a [`Document<Scope>`] declaring `::kind(blueprint)` and
//! `::blueprint(<target-kind>)`. It describes the allowed shape of target `.ctmt` documents:
//!
//! - **Header attributes** (`header_attrs`): non-standard header declarations (such as
//!   `::upstream(<$string>: <$catasto.git>)`) are required in target documents unless all of
//!   their entries (or their top-level seat) are marked `optional: true` (or have a `default`),
//!   or the attribute declaration is empty (`::attr()`).
//! - **Body and nested scopes/maps** (`MapSchema`): fixed named keys (`key: ...` or `key { ... }`)
//!   are required unless their member schema is optional — either a [`SlotSpec`] with
//!   `optional: true` or a `default`, a [`TupleSchema`] whose entries are all optional
//!   ([`TupleSchema::is_all_optional`], including empty `()`), or a [`MemberSchema::Scope`] whose
//!   entries are all optional ([`MapSchema::is_all_optional`]). Scope bindings (`key { ... }`) and
//!   value bindings (`key: (...)`) are kept distinct via [`MemberSchema`]. Dynamic keys
//!   (`<$type>: <schema>` or `<$type> { ... }`) accept any key matching `<$type>` that is not
//!   already a fixed key. Maps without a dynamic key are closed: unrecognized keys produce
//!   [`Diagnostic::UnknownKey`].

use std::collections::{HashMap, HashSet};
use std::fmt;

use tomet_ast::{Document, EntryKey, Member, Scope, Tuple, Value};
use tomet_scalar::Scalar;
use tomet_semantics::{AttributeKind, Bindings, ElementKind, classify_attribute_lenient};
use tomet_span::Span;
use tomet_spelling::scalar_spelling;
use tomet_tree::ValueExt;
use tomet_type::Type;
use tomet_validator_core::Diagnostic;
use tomet_validator_core::diagnostic::written_value;

use crate::slot::{EnumVariant, SlotSpec, SlotType};

/// Structural schema extracted from a `.blueprint.ctmt` document.
#[derive(Debug, Clone, PartialEq)]
pub struct CtmtBlueprintSchema {
    pub target_kind: String,
    /// Local type definitions declared via `::type(...)` in the blueprint header.
    pub types: HashMap<String, MemberSchema>,
    pub header_attrs: Vec<HeaderAttrSchema>,
    pub body: MapSchema,
}

/// A custom header attribute declaration extracted from a `.blueprint.ctmt` header.
#[derive(Debug, Clone, PartialEq)]
pub struct HeaderAttrSchema {
    pub name: String,
    pub value: ValueSchema,
    pub optional: bool,
    pub span: Span,
}

/// Schema for the keyed bindings of a cotomet scope or tuple.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct MapSchema {
    pub fixed: Vec<(String, MapEntrySchema)>,
    pub dynamic: Option<(SlotSpec, MemberSchema)>,
}

impl MapSchema {
    /// Returns `true` when there are neither fixed nor dynamic keyed entries.
    pub fn is_empty(&self) -> bool {
        self.fixed.is_empty() && self.dynamic.is_none()
    }

    /// Returns `true` when every fixed entry is optional and any dynamic key is also optional
    /// (or there are no entries at all).
    pub fn is_all_optional(&self) -> bool {
        self.fixed.iter().all(|(_, entry)| entry.optional)
            && self
                .dynamic
                .as_ref()
                .is_none_or(|(key_spec, _)| key_spec.optional)
    }

    /// Cycle-guarded [`MapSchema::is_all_optional`] that resolves local `::type(...)` names
    /// against `types`.
    pub(crate) fn is_all_optional_in(
        &self,
        types: &HashMap<String, MemberSchema>,
        visited: &mut HashSet<String>,
    ) -> bool {
        self.fixed.iter().all(|(_, entry)| {
            entry.optional || member_schema_is_optional_in(&entry.schema, types, visited)
        }) && self
            .dynamic
            .as_ref()
            .is_none_or(|(key_spec, _)| key_spec.optional)
    }
}

/// Schema for a keyed binding in a [`MapSchema`]: either a closed value (`key: ...`)
/// or an open scope (`key { ... }`).
#[derive(Debug, Clone, PartialEq)]
pub enum MemberSchema {
    /// A closed value bound with `key: value`.
    Value(ValueSchema),
    /// An open scope opened with `key { ... }`.
    Scope(Box<MapSchema>),
}

/// Returns `true` when a member schema may be omitted from a parent map/scope.
pub(crate) fn member_schema_is_optional(schema: &MemberSchema) -> bool {
    member_schema_is_optional_in(schema, &HashMap::new(), &mut HashSet::new())
}

/// Cycle-guarded [`member_schema_is_optional`] resolving local `::type(...)` names against `types`.
pub(crate) fn member_schema_is_optional_in(
    schema: &MemberSchema,
    types: &HashMap<String, MemberSchema>,
    visited: &mut HashSet<String>,
) -> bool {
    match schema {
        MemberSchema::Value(v) => value_schema_is_optional_in(v, types, visited),
        MemberSchema::Scope(m) => m.is_all_optional_in(types, visited),
    }
}

/// A fixed named entry inside a [`MapSchema`].
#[derive(Debug, Clone, PartialEq)]
pub struct MapEntrySchema {
    pub schema: MemberSchema,
    pub optional: bool,
    pub span: Span,
}

/// Schema for a cotomet tuple `(...)`, covering empty tuples, homogeneous lists,
/// positional tuples, keyed maps, and mixed positional + named tuples:
///
/// - empty `()` (`positional.is_empty() && named.is_empty()`) matches `()`
/// - single positional item with no named entries (`positional.len() == 1 && named.is_empty()`)
///   matches a homogeneous 0+ list
/// - pure keyed map (`positional.is_empty() && !named.is_empty()`) matches keyed entries only
/// - fixed/bounded positional or mixed tuple (`!positional.is_empty()` with either
///   `positional.len() >= 2` or `!named.is_empty()`) validates positional slots and named keys.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct TupleSchema {
    pub positional: Vec<ValueSchema>,
    pub named: MapSchema,
}

impl TupleSchema {
    /// Returns `true` for the empty tuple schema `()`.
    pub fn is_empty(&self) -> bool {
        self.positional.is_empty() && self.named.is_empty()
    }

    /// Returns `true` when this tuple schema describes a keyed-only map.
    pub fn is_pure_map(&self) -> bool {
        self.positional.is_empty() && !self.named.is_empty()
    }

    /// Returns `true` when this tuple schema describes a 0+ homogeneous list `(S)`.
    pub fn is_list(&self) -> bool {
        self.positional.len() == 1 && self.named.is_empty()
    }

    /// Returns `true` when every positional item and every named entry is optional
    /// (or the tuple is empty).
    pub fn is_all_optional(&self) -> bool {
        self.is_all_optional_in(&HashMap::new(), &mut HashSet::new())
    }

    /// Cycle-guarded [`TupleSchema::is_all_optional`] resolving local `::type(...)` names.
    pub(crate) fn is_all_optional_in(
        &self,
        types: &HashMap<String, MemberSchema>,
        visited: &mut HashSet<String>,
    ) -> bool {
        self.positional
            .iter()
            .all(|item| value_schema_is_optional_in(item, types, visited))
            && self.named.is_all_optional_in(types, visited)
    }

    /// Returns `(min_positional, max_positional)` for fixed/mixed tuples.
    ///
    /// Trailing optional positional items (marked `optional: true`, carrying a `default`,
    /// or all-optional tuples) may be omitted.
    pub fn positional_arity(&self) -> (usize, usize) {
        self.positional_arity_in(&HashMap::new())
    }

    /// [`TupleSchema::positional_arity`] resolving local `::type(...)` names against `types`.
    pub(crate) fn positional_arity_in(
        &self,
        types: &HashMap<String, MemberSchema>,
    ) -> (usize, usize) {
        let max = self.positional.len();
        let min = self
            .positional
            .iter()
            .rposition(|item| !value_schema_is_optional_in(item, types, &mut HashSet::new()))
            .map_or(0, |idx| idx + 1);
        (min, max)
    }
}

/// Recursive schema for any cotomet value in a `.blueprint.ctmt` document.
#[derive(Debug, Clone, PartialEq)]
pub enum ValueSchema {
    /// A `<$...>` type seat constraint.
    Slot(SlotSpec),
    /// A tuple, list, or map schema.
    Tuple(Box<TupleSchema>),
    /// A literal scalar constant.
    Literal(Scalar),
    /// A literal constructor call written directly outside a `<$...>` seat.
    LiteralCall { head: String, args: Tuple },
}

/// Returns `true` when a value schema may be omitted from a parent map or trailing positional slot.
pub(crate) fn value_schema_is_optional(schema: &ValueSchema) -> bool {
    value_schema_is_optional_in(schema, &HashMap::new(), &mut HashSet::new())
}

/// Cycle-guarded [`value_schema_is_optional`] resolving local `::type(...)` names against `types`.
pub(crate) fn value_schema_is_optional_in(
    schema: &ValueSchema,
    types: &HashMap<String, MemberSchema>,
    visited: &mut HashSet<String>,
) -> bool {
    match schema {
        ValueSchema::Slot(spec) => {
            if spec.optional || spec.default.is_some() {
                return true;
            }
            match &spec.ty {
                SlotType::Tuple(tuple) => tuple.is_all_optional_in(types, visited),
                SlotType::Named(name) => {
                    if !visited.insert(name.clone()) {
                        return false;
                    }
                    let res = types
                        .get(name)
                        .is_some_and(|member| member_schema_is_optional_in(member, types, visited));
                    visited.remove(name);
                    res
                }
                SlotType::Builtin(_)
                | SlotType::Constructor { .. }
                | SlotType::Enum(_)
                | SlotType::List { .. } => false,
            }
        }
        ValueSchema::Tuple(tuple) => tuple.is_all_optional_in(types, visited),
        ValueSchema::Literal(_) | ValueSchema::LiteralCall { .. } => false,
    }
}

impl fmt::Display for ValueSchema {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ValueSchema::Slot(spec) => {
                if spec.optional {
                    write!(f, "{} (optional)", spec.ty)
                } else {
                    write!(f, "{}", spec.ty)
                }
            }
            ValueSchema::Tuple(tuple) => write!(f, "{tuple}"),
            ValueSchema::Literal(s) => write!(f, "`{}`", scalar_spelling(s)),
            ValueSchema::LiteralCall { head, .. } => write!(f, "`{head}(...)`"),
        }
    }
}

impl fmt::Display for MemberSchema {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            MemberSchema::Value(v) => write!(f, "{v}"),
            MemberSchema::Scope(_) => write!(f, "{{ ... }}"),
        }
    }
}

impl fmt::Display for TupleSchema {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "(")?;
        let mut first = true;
        let mut sep = |f: &mut fmt::Formatter<'_>| -> fmt::Result {
            if !first {
                write!(f, ", ")?;
            }
            first = false;
            Ok(())
        };
        for item in &self.positional {
            sep(f)?;
            write!(f, "{item}")?;
        }
        for (name, entry) in &self.named.fixed {
            sep(f)?;
            let already_annotated = matches!(
                &entry.schema,
                MemberSchema::Value(ValueSchema::Slot(spec)) if spec.optional
            );
            match &entry.schema {
                MemberSchema::Value(val) => {
                    if entry.optional && !already_annotated {
                        write!(f, "{name}: {val} (optional)")?;
                    } else {
                        write!(f, "{name}: {val}")?;
                    }
                }
                MemberSchema::Scope(_) => {
                    if entry.optional {
                        write!(f, "{name} {{ ... }} (optional)")?;
                    } else {
                        write!(f, "{name} {{ ... }}")?;
                    }
                }
            }
        }
        if let Some((key_spec, member_schema)) = &self.named.dynamic {
            sep(f)?;
            match member_schema {
                MemberSchema::Value(val) => write!(f, "<${}>: {val}", key_spec.ty)?,
                MemberSchema::Scope(_) => write!(f, "<${}> {{ ... }}", key_spec.ty)?,
            }
        }
        write!(f, ")")
    }
}

/// Extracts a [`CtmtBlueprintSchema`] from a `.blueprint.ctmt` [`Document<Scope>`].
///
/// Returns `None` if the document has no `::blueprint(...)` declaration.
pub fn extract_ctmt_blueprint_schema(blueprint: &Document<Scope>) -> Option<CtmtBlueprintSchema> {
    let mut ignored = Vec::new();
    extract_ctmt_schema_with_errors(blueprint, &mut ignored)
}

/// Validates a `.blueprint.ctmt` document itself: checks that all `::type(...)` definitions are
/// valid (no built-in collisions, no duplicates, valid kinds, finite instances), that all
/// `TypeSlot`s decode cleanly, and that any referenced constructors (`ns.name`) exist in
/// `bindings`.
pub fn validate_ctmt_blueprint(
    blueprint: &Document<Scope>,
    bindings: &Bindings,
) -> Vec<Diagnostic> {
    let mut errors = Vec::new();
    let Some(schema) = extract_ctmt_schema_with_errors(blueprint, &mut errors) else {
        return errors;
    };
    let mut type_names: Vec<&String> = schema.types.keys().collect();
    type_names.sort();
    for name in type_names {
        check_member_schema_bindings(&schema.types[name], bindings, &mut errors);
    }
    for attr in &schema.header_attrs {
        check_value_schema_bindings(&attr.value, bindings, &mut errors);
    }
    check_map_schema_bindings(&schema.body, bindings, &mut errors);
    errors
}

/// Validates a target `.ctmt` document against a `.blueprint.ctmt` file.
pub fn validate_ctmt_against_blueprint(
    doc: &Document<Scope>,
    blueprint: &Document<Scope>,
    bindings: &Bindings,
) -> Vec<Diagnostic> {
    let Some(schema) = extract_ctmt_blueprint_schema(blueprint) else {
        return Vec::new();
    };
    validate_ctmt_against_schema(doc, &schema, bindings)
}

/// Validates a target `.ctmt` document against an extracted [`CtmtBlueprintSchema`].
pub fn validate_ctmt_against_schema(
    doc: &Document<Scope>,
    schema: &CtmtBlueprintSchema,
    bindings: &Bindings,
) -> Vec<Diagnostic> {
    let mut errors = Vec::new();

    // 1. Validate custom header attributes.
    let mut doc_attrs: Vec<(String, Value, Span)> = Vec::new();
    for decl in &doc.header {
        if !matches!(classify_attribute_lenient(decl), ElementKind::Attribute(_)) {
            let val = declaration_value(decl);
            doc_attrs.push((decl.name.to_string(), val, decl.span));
        }
    }

    for req_attr in &schema.header_attrs {
        let matching: Vec<_> = doc_attrs
            .iter()
            .filter(|(name, _, _)| name == &req_attr.name)
            .collect();
        if matching.is_empty() {
            if !req_attr.optional {
                errors.push(Diagnostic::MissingRequiredHeaderAttr {
                    name: req_attr.name.clone(),
                    kind: schema.target_kind.clone(),
                    span: doc.span,
                });
            }
        } else {
            let path = format!("::{}", req_attr.name);
            for (_, val, attr_span) in matching {
                validate_value(
                    val,
                    &req_attr.value,
                    &path,
                    &schema.target_kind,
                    *attr_span,
                    &schema.types,
                    bindings,
                    &mut HashSet::new(),
                    &mut errors,
                );
            }
        }
    }

    // 2. Validate body scope against `schema.body`.
    validate_bindings(
        doc.body.bindings(),
        &schema.body,
        "",
        &schema.target_kind,
        doc.span,
        &schema.types,
        bindings,
        &mut errors,
    );

    errors
}

fn declaration_value(decl: &tomet_ast::Attribute) -> Value {
    Value::Tuple(decl.args.clone().unwrap_or_default())
}

/// Whether a blueprint type matches closed values (`key: ...`), open scopes (`key { ... }`), or
/// both (e.g. `enum(entry, dir)`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TypeKind {
    Value,
    Scope,
    Both,
}

impl TypeKind {
    fn from_flags(can_value: bool, can_scope: bool) -> Option<Self> {
        match (can_value, can_scope) {
            (true, false) => Some(TypeKind::Value),
            (false, true) => Some(TypeKind::Scope),
            (true, true) => Some(TypeKind::Both),
            (false, false) => None,
        }
    }

    pub(crate) fn allows_scope(self) -> bool {
        matches!(self, TypeKind::Scope | TypeKind::Both)
    }
}

/// Decoded and validated `::type(...)` definitions extracted from a blueprint header.
pub(crate) struct HeaderTypes {
    pub(crate) types: HashMap<String, MemberSchema>,
    pub(crate) order: Vec<(String, Span)>,
    pub(crate) known_names: HashSet<String>,
    pub(crate) kinds: HashMap<String, TypeKind>,
}

/// Extracts and validates all `::type(...)` declarations from a blueprint header (`.blueprint.ctmt`
/// or `.blueprint.tmt`):
///
/// 1. Pass 1: collects plain type names, rejecting type-slot keys, built-in type collisions, and
///    duplicates.
/// 2. Pass 2: decodes each type's RHS with all local type names in scope (supporting forward
///    references, self-recursion, and mutual recursion).
/// 3. Refreshes cached optionality flags, computes value/scope kinds, checks kind constraints, and
///    verifies that every declared type has at least one finite instance.
pub(crate) fn extract_header_types(
    header: &[tomet_ast::Attribute],
    errors: &mut Vec<Diagnostic>,
) -> HeaderTypes {
    let mut raw_types: Vec<(String, &Member, Span)> = Vec::new();
    let mut known_names: HashSet<String> = HashSet::new();

    // Pass 1: collect type names and check for non-plain keys, built-in collisions, and duplicates.
    for decl in header {
        if classify_attribute_lenient(decl) != ElementKind::Attribute(AttributeKind::Type) {
            continue;
        }
        let Some(args) = &decl.args else {
            errors.push(Diagnostic::ExpectedEntries {
                attribute: "type",
                span: decl.span,
            });
            continue;
        };
        if !args.items().is_empty() {
            errors.push(Diagnostic::ExpectedEntries {
                attribute: "type",
                span: decl.span,
            });
        }
        for (key, member) in args.bindings().entries() {
            match key {
                EntryKey::TypeSlot(seat) => {
                    errors.push(Diagnostic::InvalidDefinition {
                        attribute: "type",
                        name: seat.to_string(),
                        reason: "a `::type` entry key must be a plain name, not a type slot"
                            .to_string(),
                        span: seat.span,
                    });
                }
                EntryKey::Name(name) => {
                    if tomet_type::Kind::from_name(name).is_some() || name == "enum" {
                        errors.push(Diagnostic::InvalidDefinition {
                            attribute: "type",
                            name: name.clone(),
                            reason: format!("cannot redefine built-in type `{name}`"),
                            span: decl.span,
                        });
                        continue;
                    }
                    if known_names.contains(name) {
                        errors.push(Diagnostic::InvalidDefinition {
                            attribute: "type",
                            name: name.clone(),
                            reason: format!("duplicate type `{name}`"),
                            span: decl.span,
                        });
                        continue;
                    }
                    known_names.insert(name.clone());
                    raw_types.push((name.clone(), member, decl.span));
                }
            }
        }
    }

    // Pass 2: decode each `::type` RHS with all local type names in scope.
    let mut types: HashMap<String, MemberSchema> = HashMap::with_capacity(raw_types.len());
    let mut order: Vec<(String, Span)> = Vec::with_capacity(raw_types.len());
    for (name, member, span) in raw_types {
        let schema = extract_member_schema(member, span, &known_names, errors);
        types.insert(name.clone(), schema);
        order.push((name, span));
    }

    // Refresh cached optionality flags once all local types are decoded.
    let types_snapshot = types.clone();
    for member in types.values_mut() {
        refresh_optional_member(member, &types_snapshot);
    }

    // Compute Value vs Scope kinds and validate kind constraints inside `::type` definitions.
    let kinds = compute_type_kinds(&types);
    for (name, _) in &order {
        if let Some(member) = types.get(name) {
            check_member_kinds(member, &kinds, errors);
        }
    }

    // Verify every declared type has at least one finite instance.
    check_types_inhabited(&types, &order, errors);

    HeaderTypes {
        types,
        order,
        known_names,
        kinds,
    }
}

fn extract_ctmt_schema_with_errors(
    blueprint: &Document<Scope>,
    errors: &mut Vec<Diagnostic>,
) -> Option<CtmtBlueprintSchema> {
    let mut target_kind = "unknown".to_string();
    let mut found_blueprint = false;

    for decl in &blueprint.header {
        if classify_attribute_lenient(decl) == ElementKind::Attribute(AttributeKind::Blueprint) {
            found_blueprint = true;
            if let Some(args) = &decl.args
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

    let header_types = extract_header_types(&blueprint.header, errors);

    let mut header_attrs = Vec::new();
    for decl in &blueprint.header {
        if !matches!(classify_attribute_lenient(decl), ElementKind::Attribute(_)) {
            let raw_val = declaration_value(decl);
            let mut schema =
                extract_value_schema(&raw_val, decl.span, &header_types.known_names, errors);
            refresh_optional_value(&mut schema, &header_types.types);
            check_value_kinds(&schema, &header_types.kinds, false, "a header attribute", errors);
            let optional =
                value_schema_is_optional_in(&schema, &header_types.types, &mut HashSet::new());
            header_attrs.push(HeaderAttrSchema {
                name: decl.name.to_string(),
                value: schema,
                optional,
                span: decl.span,
            });
        }
    }

    let mut body = extract_bindings_schema(
        blueprint.body.bindings(),
        blueprint.span,
        &header_types.known_names,
        errors,
    );
    refresh_optional_map(&mut body, &header_types.types);
    check_map_kinds(&body, &header_types.kinds, errors);

    Some(CtmtBlueprintSchema {
        target_kind,
        types: header_types.types,
        header_attrs,
        body,
    })
}

fn refresh_optional_member(schema: &mut MemberSchema, types: &HashMap<String, MemberSchema>) {
    match schema {
        MemberSchema::Value(v) => refresh_optional_value(v, types),
        MemberSchema::Scope(m) => refresh_optional_map(m, types),
    }
}

fn refresh_optional_map(map: &mut MapSchema, types: &HashMap<String, MemberSchema>) {
    for (_, entry) in &mut map.fixed {
        refresh_optional_member(&mut entry.schema, types);
        entry.optional = member_schema_is_optional_in(&entry.schema, types, &mut HashSet::new());
    }
    if let Some((_, val_schema)) = &mut map.dynamic {
        refresh_optional_member(val_schema, types);
    }
}

fn refresh_optional_tuple(tuple: &mut TupleSchema, types: &HashMap<String, MemberSchema>) {
    for item in &mut tuple.positional {
        refresh_optional_value(item, types);
    }
    refresh_optional_map(&mut tuple.named, types);
}

fn refresh_optional_value(schema: &mut ValueSchema, types: &HashMap<String, MemberSchema>) {
    match schema {
        ValueSchema::Tuple(tuple) => refresh_optional_tuple(tuple, types),
        ValueSchema::Slot(spec) => match &mut spec.ty {
            SlotType::Tuple(tuple) => refresh_optional_tuple(tuple, types),
            SlotType::List { item, .. } => refresh_optional_value(item, types),
            SlotType::Enum(variants) => refresh_optional_enum_variants(variants, types),
            SlotType::Builtin(_) | SlotType::Named(_) | SlotType::Constructor { .. } => {}
        },
        ValueSchema::Literal(_) | ValueSchema::LiteralCall { .. } => {}
    }
}

fn refresh_optional_enum_variants(
    variants: &mut [EnumVariant],
    types: &HashMap<String, MemberSchema>,
) {
    for variant in variants {
        match variant {
            EnumVariant::Tuple(tuple) => refresh_optional_tuple(tuple, types),
            EnumVariant::List { item, .. } => refresh_optional_value(item, types),
            EnumVariant::Enum(nested) => refresh_optional_enum_variants(nested, types),
            EnumVariant::Literal(_)
            | EnumVariant::Named(_)
            | EnumVariant::Constructor { .. }
            | EnumVariant::Type(_) => {}
        }
    }
}

fn compute_type_kinds(types: &HashMap<String, MemberSchema>) -> HashMap<String, TypeKind> {
    let mut can_value: HashMap<String, bool> = types.keys().map(|k| (k.clone(), false)).collect();
    let mut can_scope: HashMap<String, bool> = types.keys().map(|k| (k.clone(), false)).collect();

    loop {
        let mut changed = false;
        for (name, member) in types {
            let (v, s) = member_kind_flags(member, &can_value, &can_scope);
            if v && !can_value[name] {
                can_value.insert(name.clone(), true);
                changed = true;
            }
            if s && !can_scope[name] {
                can_scope.insert(name.clone(), true);
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }

    let mut kinds = HashMap::with_capacity(types.len());
    for name in types.keys() {
        if let Some(kind) = TypeKind::from_flags(can_value[name], can_scope[name]) {
            kinds.insert(name.clone(), kind);
        }
    }
    kinds
}

fn member_kind_flags(
    schema: &MemberSchema,
    can_value: &HashMap<String, bool>,
    can_scope: &HashMap<String, bool>,
) -> (bool, bool) {
    match schema {
        MemberSchema::Scope(_) => (false, true),
        MemberSchema::Value(v) => value_kind_flags(v, can_value, can_scope),
    }
}

fn value_kind_flags(
    schema: &ValueSchema,
    can_value: &HashMap<String, bool>,
    can_scope: &HashMap<String, bool>,
) -> (bool, bool) {
    match schema {
        ValueSchema::Literal(_) | ValueSchema::LiteralCall { .. } | ValueSchema::Tuple(_) => {
            (true, false)
        }
        ValueSchema::Slot(spec) => slot_type_kind_flags(&spec.ty, can_value, can_scope),
    }
}

fn slot_type_kind_flags(
    ty: &SlotType,
    can_value: &HashMap<String, bool>,
    can_scope: &HashMap<String, bool>,
) -> (bool, bool) {
    match ty {
        SlotType::Builtin(_)
        | SlotType::Constructor { .. }
        | SlotType::Tuple(_)
        | SlotType::List { .. } => (true, false),
        SlotType::Named(name) => (
            can_value.get(name).copied().unwrap_or(false),
            can_scope.get(name).copied().unwrap_or(false),
        ),
        SlotType::Enum(variants) => enum_variants_kind_flags(variants, can_value, can_scope),
    }
}

fn enum_variants_kind_flags(
    variants: &[EnumVariant],
    can_value: &HashMap<String, bool>,
    can_scope: &HashMap<String, bool>,
) -> (bool, bool) {
    let mut v = false;
    let mut s = false;
    for variant in variants {
        let (vv, ss) = match variant {
            EnumVariant::Literal(_)
            | EnumVariant::Constructor { .. }
            | EnumVariant::Type(_)
            | EnumVariant::Tuple(_)
            | EnumVariant::List { .. } => (true, false),
            EnumVariant::Named(name) => (
                can_value.get(name).copied().unwrap_or(false),
                can_scope.get(name).copied().unwrap_or(false),
            ),
            EnumVariant::Enum(nested) => enum_variants_kind_flags(nested, can_value, can_scope),
        };
        v |= vv;
        s |= ss;
    }
    (v, s)
}

fn slot_type_allows_scope(ty: &SlotType, kinds: &HashMap<String, TypeKind>) -> bool {
    match ty {
        SlotType::Named(name) => kinds.get(name).is_some_and(|k| k.allows_scope()),
        SlotType::Enum(variants) => variants
            .iter()
            .any(|v| enum_variant_allows_scope(v, kinds)),
        SlotType::Builtin(_)
        | SlotType::Constructor { .. }
        | SlotType::Tuple(_)
        | SlotType::List { .. } => false,
    }
}

fn enum_variant_allows_scope(variant: &EnumVariant, kinds: &HashMap<String, TypeKind>) -> bool {
    match variant {
        EnumVariant::Named(name) => kinds.get(name).is_some_and(|k| k.allows_scope()),
        EnumVariant::Enum(nested) => nested.iter().any(|v| enum_variant_allows_scope(v, kinds)),
        EnumVariant::Literal(_)
        | EnumVariant::Constructor { .. }
        | EnumVariant::Type(_)
        | EnumVariant::Tuple(_)
        | EnumVariant::List { .. } => false,
    }
}

fn check_member_kinds(
    schema: &MemberSchema,
    kinds: &HashMap<String, TypeKind>,
    errors: &mut Vec<Diagnostic>,
) {
    match schema {
        MemberSchema::Scope(map) => check_map_kinds(map, kinds, errors),
        MemberSchema::Value(val) => check_value_kinds(val, kinds, true, "a member", errors),
    }
}

fn check_map_kinds(
    map: &MapSchema,
    kinds: &HashMap<String, TypeKind>,
    errors: &mut Vec<Diagnostic>,
) {
    for (_, entry) in &map.fixed {
        check_member_kinds(&entry.schema, kinds, errors);
    }
    if let Some((key_spec, val_schema)) = &map.dynamic {
        check_slot_kinds(key_spec, kinds, false, "a dynamic map key", errors);
        check_member_kinds(val_schema, kinds, errors);
    }
}

fn check_tuple_kinds(
    tuple: &TupleSchema,
    kinds: &HashMap<String, TypeKind>,
    errors: &mut Vec<Diagnostic>,
) {
    for item in &tuple.positional {
        check_value_kinds(item, kinds, false, "a positional tuple item", errors);
    }
    check_map_kinds(&tuple.named, kinds, errors);
}

fn check_value_kinds(
    schema: &ValueSchema,
    kinds: &HashMap<String, TypeKind>,
    allow_scope: bool,
    context: &str,
    errors: &mut Vec<Diagnostic>,
) {
    match schema {
        ValueSchema::Slot(spec) => check_slot_kinds(spec, kinds, allow_scope, context, errors),
        ValueSchema::Tuple(tuple) => check_tuple_kinds(tuple, kinds, errors),
        ValueSchema::Literal(_) | ValueSchema::LiteralCall { .. } => {}
    }
}

pub(crate) fn check_slot_kinds(
    spec: &SlotSpec,
    kinds: &HashMap<String, TypeKind>,
    allow_scope: bool,
    context: &str,
    errors: &mut Vec<Diagnostic>,
) {
    if slot_type_allows_scope(&spec.ty, kinds) {
        if !allow_scope {
            errors.push(Diagnostic::InvalidTypeSlot {
                slot: format!("<${}>", spec.ty),
                reason: format!("scope type `{}` cannot be used as {context}", spec.ty),
                span: spec.span,
            });
            return;
        }
        if spec.default.is_some() {
            errors.push(Diagnostic::InvalidTypeSlot {
                slot: format!("<${}>", spec.ty),
                reason: format!("scope type `{}` cannot carry a `default` value", spec.ty),
                span: spec.span,
            });
        }
    }
    match &spec.ty {
        SlotType::List { item, .. } => {
            check_value_kinds(item, kinds, false, "a `list` item", errors);
        }
        SlotType::Tuple(tuple) => check_tuple_kinds(tuple, kinds, errors),
        SlotType::Enum(variants) => check_enum_variants_kinds(variants, kinds, errors),
        SlotType::Builtin(_) | SlotType::Named(_) | SlotType::Constructor { .. } => {}
    }
}

fn check_enum_variants_kinds(
    variants: &[EnumVariant],
    kinds: &HashMap<String, TypeKind>,
    errors: &mut Vec<Diagnostic>,
) {
    for variant in variants {
        match variant {
            EnumVariant::List { item, .. } => {
                check_value_kinds(item, kinds, false, "a `list` item", errors);
            }
            EnumVariant::Tuple(tuple) => check_tuple_kinds(tuple, kinds, errors),
            EnumVariant::Enum(nested) => check_enum_variants_kinds(nested, kinds, errors),
            EnumVariant::Literal(_)
            | EnumVariant::Named(_)
            | EnumVariant::Constructor { .. }
            | EnumVariant::Type(_) => {}
        }
    }
}

fn check_types_inhabited(
    types: &HashMap<String, MemberSchema>,
    order: &[(String, Span)],
    errors: &mut Vec<Diagnostic>,
) {
    let mut inhabited: HashSet<String> = HashSet::new();
    loop {
        let mut changed = false;
        for (name, member) in types {
            if !inhabited.contains(name) && member_is_inhabited(member, types, &inhabited) {
                inhabited.insert(name.clone());
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }

    for (name, span) in order {
        if !inhabited.contains(name) {
            errors.push(Diagnostic::InvalidDefinition {
                attribute: "type",
                name: name.clone(),
                reason: format!("recursive type `{name}` has no finite instance"),
                span: *span,
            });
        }
    }
}

fn member_is_inhabited(
    schema: &MemberSchema,
    types: &HashMap<String, MemberSchema>,
    inhabited: &HashSet<String>,
) -> bool {
    match schema {
        MemberSchema::Value(v) => value_is_inhabited(v, types, inhabited),
        MemberSchema::Scope(m) => map_is_inhabited(m, types, inhabited),
    }
}

fn map_is_inhabited(
    map: &MapSchema,
    types: &HashMap<String, MemberSchema>,
    inhabited: &HashSet<String>,
) -> bool {
    let fixed_ok = map
        .fixed
        .iter()
        .all(|(_, entry)| entry.optional || member_is_inhabited(&entry.schema, types, inhabited));
    if !fixed_ok {
        return false;
    }
    match &map.dynamic {
        None => true,
        Some((key_spec, _)) if key_spec.optional => true,
        Some((key_spec, val_schema)) => {
            slot_is_inhabited(key_spec, types, inhabited)
                && member_is_inhabited(val_schema, types, inhabited)
        }
    }
}

fn tuple_is_inhabited(
    tuple: &TupleSchema,
    types: &HashMap<String, MemberSchema>,
    inhabited: &HashSet<String>,
) -> bool {
    if tuple.is_empty() || tuple.is_list() {
        return true;
    }
    if tuple.is_pure_map() {
        return map_is_inhabited(&tuple.named, types, inhabited);
    }
    let (min_pos, _) = tuple.positional_arity_in(types);
    tuple.positional[..min_pos]
        .iter()
        .all(|item| value_is_inhabited(item, types, inhabited))
        && map_is_inhabited(&tuple.named, types, inhabited)
}

fn value_is_inhabited(
    schema: &ValueSchema,
    types: &HashMap<String, MemberSchema>,
    inhabited: &HashSet<String>,
) -> bool {
    match schema {
        ValueSchema::Literal(_) | ValueSchema::LiteralCall { .. } => true,
        ValueSchema::Tuple(t) => tuple_is_inhabited(t, types, inhabited),
        ValueSchema::Slot(spec) => slot_is_inhabited(spec, types, inhabited),
    }
}

fn slot_is_inhabited(
    spec: &SlotSpec,
    types: &HashMap<String, MemberSchema>,
    inhabited: &HashSet<String>,
) -> bool {
    match &spec.ty {
        SlotType::Builtin(_) | SlotType::Constructor { .. } => true,
        SlotType::Named(name) => inhabited.contains(name),
        SlotType::Enum(variants) => variants
            .iter()
            .any(|v| variant_is_inhabited(v, types, inhabited)),
        SlotType::Tuple(t) => tuple_is_inhabited(t, types, inhabited),
        SlotType::List { item, length } => {
            length.is_none_or(|n| n == 0) || value_is_inhabited(item, types, inhabited)
        }
    }
}

fn variant_is_inhabited(
    variant: &EnumVariant,
    types: &HashMap<String, MemberSchema>,
    inhabited: &HashSet<String>,
) -> bool {
    match variant {
        EnumVariant::Literal(_) | EnumVariant::Constructor { .. } | EnumVariant::Type(_) => true,
        EnumVariant::Named(name) => inhabited.contains(name),
        EnumVariant::Enum(nested) => nested
            .iter()
            .any(|v| variant_is_inhabited(v, types, inhabited)),
        EnumVariant::Tuple(t) => tuple_is_inhabited(t, types, inhabited),
        EnumVariant::List { item, length } => {
            length.is_none_or(|n| n == 0) || value_is_inhabited(item, types, inhabited)
        }
    }
}

fn extract_value_schema(
    val: &Value,
    span: Span,
    known_types: &HashSet<String>,
    errors: &mut Vec<Diagnostic>,
) -> ValueSchema {
    match val {
        Value::TypeSlot(seat) => match SlotSpec::from_type_slot_in(seat, known_types) {
            Ok(spec) => ValueSchema::Slot(spec),
            Err(reason) => {
                errors.push(Diagnostic::InvalidTypeSlot {
                    slot: seat.to_string(),
                    reason,
                    span: seat.span,
                });
                ValueSchema::Tuple(Box::default())
            }
        },
        Value::Tuple(tuple) => {
            ValueSchema::Tuple(Box::new(extract_tuple_schema(tuple, span, known_types, errors)))
        }
        Value::Scalar(s) => ValueSchema::Literal(s.clone()),
        Value::Constructor(head, args) => ValueSchema::LiteralCall {
            head: head.clone(),
            args: args.clone(),
        },
        other => {
            errors.push(Diagnostic::InvalidTypeSlot {
                slot: written_value(other),
                reason: "unsupported value in blueprint schema".to_string(),
                span,
            });
            ValueSchema::Tuple(Box::default())
        }
    }
}

fn extract_member_schema(
    member: &Member,
    span: Span,
    known_types: &HashSet<String>,
    errors: &mut Vec<Diagnostic>,
) -> MemberSchema {
    match member {
        Member::Value(val) => {
            MemberSchema::Value(extract_value_schema(val, span, known_types, errors))
        }
        Member::Scope(scope) => {
            let scope_span = scope.spans().first().copied().unwrap_or(span);
            MemberSchema::Scope(Box::new(extract_bindings_schema(
                scope.bindings(),
                scope_span,
                known_types,
                errors,
            )))
        }
    }
}

fn extract_bindings_schema(
    bindings: &tomet_ast::Bindings,
    span: Span,
    known_types: &HashSet<String>,
    errors: &mut Vec<Diagnostic>,
) -> MapSchema {
    let mut fixed = Vec::new();
    let mut dynamic: Option<(SlotSpec, MemberSchema)> = None;

    for (key, member) in bindings.entries() {
        match key {
            EntryKey::Name(name) => {
                let member_schema = extract_member_schema(member, span, known_types, errors);
                let optional = member_schema_is_optional(&member_schema);
                fixed.push((
                    name.clone(),
                    MapEntrySchema {
                        schema: member_schema,
                        optional,
                        span,
                    },
                ));
            }
            EntryKey::TypeSlot(seat) => {
                let member_schema = extract_member_schema(member, seat.span, known_types, errors);
                match SlotSpec::from_type_slot_in(seat, known_types) {
                    Ok(key_spec) => {
                        if dynamic.is_some() {
                            errors.push(Diagnostic::InvalidTypeSlot {
                                slot: seat.to_string(),
                                reason: "a map schema may declare at most one dynamic key"
                                    .to_string(),
                                span: seat.span,
                            });
                        } else {
                            dynamic = Some((key_spec, member_schema));
                        }
                    }
                    Err(reason) => {
                        errors.push(Diagnostic::InvalidTypeSlot {
                            slot: seat.to_string(),
                            reason,
                            span: seat.span,
                        });
                    }
                }
            }
        }
    }

    MapSchema { fixed, dynamic }
}

fn extract_tuple_schema(
    tuple: &Tuple,
    span: Span,
    known_types: &HashSet<String>,
    errors: &mut Vec<Diagnostic>,
) -> TupleSchema {
    let tuple_span = tuple.span().unwrap_or(span);
    let positional = tuple
        .items()
        .iter()
        .map(|item| extract_value_schema(item, tuple_span, known_types, errors))
        .collect();
    let named = extract_bindings_schema(tuple.bindings(), tuple_span, known_types, errors);
    TupleSchema { positional, named }
}

pub(crate) fn check_member_schema_bindings(
    schema: &MemberSchema,
    bindings: &Bindings,
    errors: &mut Vec<Diagnostic>,
) {
    match schema {
        MemberSchema::Value(v) => check_value_schema_bindings(v, bindings, errors),
        MemberSchema::Scope(m) => check_map_schema_bindings(m, bindings, errors),
    }
}

fn check_map_schema_bindings(map: &MapSchema, bindings: &Bindings, errors: &mut Vec<Diagnostic>) {
    for (_, entry) in &map.fixed {
        check_member_schema_bindings(&entry.schema, bindings, errors);
    }
    if let Some((key_spec, member_schema)) = &map.dynamic {
        check_slot_bindings(key_spec, bindings, errors);
        check_member_schema_bindings(member_schema, bindings, errors);
    }
}

fn check_tuple_schema_bindings(
    tuple: &TupleSchema,
    bindings: &Bindings,
    errors: &mut Vec<Diagnostic>,
) {
    for item in &tuple.positional {
        check_value_schema_bindings(item, bindings, errors);
    }
    check_map_schema_bindings(&tuple.named, bindings, errors);
}

fn check_value_schema_bindings(
    schema: &ValueSchema,
    bindings: &Bindings,
    errors: &mut Vec<Diagnostic>,
) {
    match schema {
        ValueSchema::Slot(spec) => check_slot_bindings(spec, bindings, errors),
        ValueSchema::Tuple(tuple) => check_tuple_schema_bindings(tuple, bindings, errors),
        ValueSchema::Literal(_) | ValueSchema::LiteralCall { .. } => {}
    }
}

pub(crate) fn check_slot_bindings(
    spec: &SlotSpec,
    bindings: &Bindings,
    errors: &mut Vec<Diagnostic>,
) {
    match &spec.ty {
        SlotType::Builtin(_) | SlotType::Named(_) => {}
        SlotType::Constructor { namespace, name } => {
            check_constructor_exists(namespace, name, spec.span, bindings, errors);
        }
        SlotType::Enum(variants) => {
            check_enum_variants_bindings(variants, spec.span, bindings, errors);
        }
        SlotType::Tuple(tuple) => check_tuple_schema_bindings(tuple, bindings, errors),
        SlotType::List { item, .. } => check_value_schema_bindings(item, bindings, errors),
    }
}

fn check_enum_variants_bindings(
    variants: &[EnumVariant],
    span: Span,
    bindings: &Bindings,
    errors: &mut Vec<Diagnostic>,
) {
    for variant in variants {
        match variant {
            EnumVariant::Literal(_) | EnumVariant::Type(_) | EnumVariant::Named(_) => {}
            EnumVariant::Constructor { namespace, name } => {
                check_constructor_exists(namespace, name, span, bindings, errors);
            }
            EnumVariant::Enum(nested) => {
                check_enum_variants_bindings(nested, span, bindings, errors);
            }
            EnumVariant::Tuple(tuple) => {
                check_tuple_schema_bindings(tuple, bindings, errors);
            }
            EnumVariant::List { item, .. } => {
                check_value_schema_bindings(item, bindings, errors);
            }
        }
    }
}

fn check_constructor_exists(
    namespace: &str,
    name: &str,
    span: Span,
    bindings: &Bindings,
    errors: &mut Vec<Diagnostic>,
) {
    let full = format!("{namespace}.{name}");
    let Some(vocab) = bindings.vocabulary_in_scope(namespace) else {
        errors.push(Diagnostic::UnknownConstructor {
            name: full,
            unbound_namespace: Some(namespace.to_string()),
            known: Vec::new(),
            span,
        });
        return;
    };
    if !vocab.constructors.contains_key(name) {
        errors.push(Diagnostic::UnknownConstructor {
            name: full,
            unbound_namespace: None,
            known: vocab.constructors.keys().cloned().collect(),
            span,
        });
    }
}

#[allow(clippy::too_many_arguments)]
fn validate_map(
    tuple: &Tuple,
    schema: &MapSchema,
    path: &str,
    kind: &str,
    span: Span,
    types: &HashMap<String, MemberSchema>,
    bindings: &Bindings,
    errors: &mut Vec<Diagnostic>,
) {
    // Reject unexpected positional items when the schema is a map.
    if !schema.is_empty() {
        for item in tuple.unnamed() {
            errors.push(Diagnostic::InvalidBlueprintValue {
                path: display_path(path),
                expected: "keyed entries".to_string(),
                value: written_value(item),
                span,
            });
        }
    }
    validate_bindings(
        tuple.bindings(),
        schema,
        path,
        kind,
        span,
        types,
        bindings,
        errors,
    );
}

#[allow(clippy::too_many_arguments)]
fn validate_member(
    member: &Member,
    schema: &MemberSchema,
    path: &str,
    kind: &str,
    span: Span,
    types: &HashMap<String, MemberSchema>,
    bindings: &Bindings,
    errors: &mut Vec<Diagnostic>,
) {
    match (member, schema) {
        (Member::Value(val), MemberSchema::Value(val_schema)) => {
            validate_value(
                val,
                val_schema,
                path,
                kind,
                span,
                types,
                bindings,
                &mut HashSet::new(),
                errors,
            );
        }
        (Member::Scope(scope), MemberSchema::Scope(map_schema)) => {
            let scope_span = scope.spans().first().copied().unwrap_or(span);
            validate_bindings(
                scope.bindings(),
                map_schema,
                path,
                kind,
                scope_span,
                types,
                bindings,
                errors,
            );
        }
        (Member::Value(val), MemberSchema::Scope(_)) => {
            errors.push(Diagnostic::InvalidBlueprintValue {
                path: display_path(path),
                expected: "a scope `{ ... }`".to_string(),
                value: written_value(val),
                span,
            });
        }
        (Member::Scope(scope), MemberSchema::Value(val_schema)) => {
            let scope_span = scope.spans().first().copied().unwrap_or(span);
            validate_scope_against_value_schema(
                scope,
                val_schema,
                path,
                kind,
                scope_span,
                types,
                bindings,
                &mut HashSet::new(),
                errors,
            );
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn validate_scope_against_value_schema(
    scope: &Scope,
    val_schema: &ValueSchema,
    path: &str,
    kind: &str,
    scope_span: Span,
    types: &HashMap<String, MemberSchema>,
    bindings: &Bindings,
    visiting: &mut HashSet<String>,
    errors: &mut Vec<Diagnostic>,
) {
    let ValueSchema::Slot(spec) = val_schema else {
        errors.push(Diagnostic::InvalidBlueprintValue {
            path: display_path(path),
            expected: val_schema.to_string(),
            value: "{ ... }".to_string(),
            span: scope_span,
        });
        return;
    };

    let mut scope_candidates: Vec<&MapSchema> = Vec::new();
    collect_scope_candidates_slot(&spec.ty, types, visiting, &mut scope_candidates);

    match scope_candidates.as_slice() {
        [] => {
            errors.push(Diagnostic::InvalidBlueprintValue {
                path: display_path(path),
                expected: val_schema.to_string(),
                value: "{ ... }".to_string(),
                span: scope_span,
            });
        }
        [only] => {
            validate_bindings(
                scope.bindings(),
                only,
                path,
                kind,
                scope_span,
                types,
                bindings,
                errors,
            );
        }
        many => {
            let matched = many.iter().any(|candidate| {
                let mut scratch = Vec::new();
                validate_bindings(
                    scope.bindings(),
                    candidate,
                    path,
                    kind,
                    scope_span,
                    types,
                    bindings,
                    &mut scratch,
                );
                scratch.is_empty()
            });
            if !matched {
                errors.push(Diagnostic::InvalidBlueprintValue {
                    path: display_path(path),
                    expected: val_schema.to_string(),
                    value: "{ ... }".to_string(),
                    span: scope_span,
                });
            }
        }
    }
}

fn collect_scope_candidates_slot<'a>(
    ty: &SlotType,
    types: &'a HashMap<String, MemberSchema>,
    visiting: &mut HashSet<String>,
    out: &mut Vec<&'a MapSchema>,
) {
    match ty {
        SlotType::Named(name) => collect_scope_candidates_named(name, types, visiting, out),
        SlotType::Enum(variants) => {
            for variant in variants {
                collect_scope_candidates_variant(variant, types, visiting, out);
            }
        }
        SlotType::Builtin(_)
        | SlotType::Constructor { .. }
        | SlotType::Tuple(_)
        | SlotType::List { .. } => {}
    }
}

fn collect_scope_candidates_variant<'a>(
    variant: &EnumVariant,
    types: &'a HashMap<String, MemberSchema>,
    visiting: &mut HashSet<String>,
    out: &mut Vec<&'a MapSchema>,
) {
    match variant {
        EnumVariant::Named(name) => collect_scope_candidates_named(name, types, visiting, out),
        EnumVariant::Enum(nested) => {
            for v in nested {
                collect_scope_candidates_variant(v, types, visiting, out);
            }
        }
        EnumVariant::Literal(_)
        | EnumVariant::Constructor { .. }
        | EnumVariant::Type(_)
        | EnumVariant::Tuple(_)
        | EnumVariant::List { .. } => {}
    }
}

fn collect_scope_candidates_named<'a>(
    name: &str,
    types: &'a HashMap<String, MemberSchema>,
    visiting: &mut HashSet<String>,
    out: &mut Vec<&'a MapSchema>,
) {
    if !visiting.insert(name.to_string()) {
        return;
    }
    if let Some(member) = types.get(name) {
        match member {
            MemberSchema::Scope(map) => out.push(map),
            MemberSchema::Value(ValueSchema::Slot(spec)) => {
                collect_scope_candidates_slot(&spec.ty, types, visiting, out);
            }
            MemberSchema::Value(_) => {}
        }
    }
    visiting.remove(name);
}

#[allow(clippy::too_many_arguments)]
fn validate_bindings(
    doc_bindings: &tomet_ast::Bindings,
    schema: &MapSchema,
    path: &str,
    kind: &str,
    span: Span,
    types: &HashMap<String, MemberSchema>,
    bindings: &Bindings,
    errors: &mut Vec<Diagnostic>,
) {
    // Check required fixed keys.
    for (req_key, entry_schema) in &schema.fixed {
        let child_path = join_path(path, req_key);
        match doc_bindings.get(req_key) {
            Some(member) => {
                validate_member(
                    member,
                    &entry_schema.schema,
                    &child_path,
                    kind,
                    span,
                    types,
                    bindings,
                    errors,
                );
            }
            None if !entry_schema.optional => {
                errors.push(Diagnostic::MissingRequiredKey {
                    key: child_path,
                    kind: kind.to_string(),
                    span,
                });
            }
            None => {}
        }
    }

    // Check remaining named entries against `dynamic` or reject as unknown.
    for (doc_key, doc_member) in doc_bindings.named() {
        if schema.fixed.iter().any(|(k, _)| k == doc_key) {
            continue;
        }
        let child_path = join_path(path, doc_key);
        if let Some((key_spec, member_schema)) = &schema.dynamic {
            let key_scalar =
                Scalar::from_bare(doc_key).unwrap_or_else(|_| Scalar::Text(doc_key.to_string()));
            let key_val = Value::Scalar(key_scalar);
            validate_slot(
                &key_val,
                key_spec,
                &format!("{child_path} (key)"),
                kind,
                span,
                types,
                bindings,
                &mut HashSet::new(),
                errors,
            );
            validate_member(
                doc_member,
                member_schema,
                &child_path,
                kind,
                span,
                types,
                bindings,
                errors,
            );
        } else {
            errors.push(Diagnostic::UnknownKey {
                key: child_path,
                kind: kind.to_string(),
                span,
            });
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn validate_tuple_value(
    val: &Value,
    schema: &TupleSchema,
    path: &str,
    kind: &str,
    span: Span,
    types: &HashMap<String, MemberSchema>,
    bindings: &Bindings,
    errors: &mut Vec<Diagnostic>,
) {
    let Value::Tuple(tuple) = val else {
        let expected = if schema.is_empty() {
            "an empty tuple `()`"
        } else if schema.is_pure_map() {
            "a map"
        } else if schema.is_list() {
            "a list"
        } else {
            "a tuple"
        };
        errors.push(Diagnostic::InvalidBlueprintValue {
            path: display_path(path),
            expected: expected.to_string(),
            value: written_value(val),
            span,
        });
        return;
    };

    if schema.is_empty() {
        if !tuple.is_empty() {
            errors.push(Diagnostic::InvalidBlueprintValue {
                path: display_path(path),
                expected: "an empty tuple `()`".to_string(),
                value: written_value(val),
                span,
            });
        }
        return;
    }

    if schema.is_pure_map() {
        validate_map(
            tuple,
            &schema.named,
            path,
            kind,
            span,
            types,
            bindings,
            errors,
        );
        return;
    }

    if schema.is_list() {
        if !tuple.has_no_bindings() {
            errors.push(Diagnostic::InvalidBlueprintValue {
                path: display_path(path),
                expected: "a list".to_string(),
                value: written_value(val),
                span,
            });
            return;
        }
        for (i, item) in tuple.items().iter().enumerate() {
            let item_path = format!("{}[{i}]", display_path(path));
            validate_value(
                item,
                &schema.positional[0],
                &item_path,
                kind,
                span,
                types,
                bindings,
                &mut HashSet::new(),
                errors,
            );
        }
        return;
    }

    let (min_pos, max_pos) = schema.positional_arity_in(types);
    if schema.named.is_empty() && !tuple.has_no_bindings() {
        errors.push(Diagnostic::InvalidBlueprintValue {
            path: display_path(path),
            expected: positional_arity_expected(min_pos, max_pos, false),
            value: written_value(val),
            span,
        });
        return;
    }

    let unnamed: Vec<&Value> = tuple.unnamed().collect();
    if unnamed.len() < min_pos || unnamed.len() > max_pos {
        errors.push(Diagnostic::InvalidBlueprintValue {
            path: display_path(path),
            expected: positional_arity_expected(min_pos, max_pos, !schema.named.is_empty()),
            value: written_value(val),
            span,
        });
    } else {
        for (i, (item, item_schema)) in unnamed.iter().zip(schema.positional.iter()).enumerate() {
            let item_path = format!("{}[{i}]", display_path(path));
            validate_value(
                item,
                item_schema,
                &item_path,
                kind,
                span,
                types,
                bindings,
                &mut HashSet::new(),
                errors,
            );
        }
    }

    if !schema.named.is_empty() {
        validate_bindings(
            tuple.bindings(),
            &schema.named,
            path,
            kind,
            span,
            types,
            bindings,
            errors,
        );
    }
}

fn positional_arity_expected(min: usize, max: usize, has_named: bool) -> String {
    if min == max {
        if has_named {
            let noun = if max == 1 { "item" } else { "items" };
            format!("{max} positional {noun}")
        } else {
            format!("a tuple of {max} items")
        }
    } else if has_named {
        format!("{min}..={max} positional items")
    } else {
        format!("a tuple of {min}..={max} items")
    }
}

pub(crate) fn value_matches_tuple(
    val: &Value,
    schema: &TupleSchema,
    path: &str,
    kind: &str,
    span: Span,
    bindings: &Bindings,
) -> bool {
    value_matches_tuple_in(val, schema, path, kind, span, &HashMap::new(), bindings)
}

fn value_matches_tuple_in(
    val: &Value,
    schema: &TupleSchema,
    path: &str,
    kind: &str,
    span: Span,
    types: &HashMap<String, MemberSchema>,
    bindings: &Bindings,
) -> bool {
    let mut scratch = Vec::new();
    validate_tuple_value(val, schema, path, kind, span, types, bindings, &mut scratch);
    scratch.is_empty()
}

/// Returns `true` when `val` conforms to `spec` with local `types` and `bindings` in scope.
pub(crate) fn value_matches_slot_in(
    val: &Value,
    spec: &SlotSpec,
    types: &HashMap<String, MemberSchema>,
    bindings: &Bindings,
) -> bool {
    let mut scratch = Vec::new();
    validate_slot(
        val,
        spec,
        "",
        "",
        Span::dummy(),
        types,
        bindings,
        &mut HashSet::new(),
        &mut scratch,
    );
    scratch.is_empty()
}

#[allow(clippy::too_many_arguments)]
fn validate_list_value(
    val: &Value,
    item: &ValueSchema,
    length: Option<usize>,
    expected: String,
    path: &str,
    kind: &str,
    span: Span,
    types: &HashMap<String, MemberSchema>,
    bindings: &Bindings,
    errors: &mut Vec<Diagnostic>,
) {
    let Value::Tuple(tuple) = val else {
        errors.push(Diagnostic::InvalidBlueprintValue {
            path: display_path(path),
            expected,
            value: written_value(val),
            span,
        });
        return;
    };
    if !tuple.has_no_bindings() {
        errors.push(Diagnostic::InvalidBlueprintValue {
            path: display_path(path),
            expected,
            value: written_value(val),
            span,
        });
        return;
    }
    if let Some(expected_len) = length
        && tuple.items().len() != expected_len
    {
        errors.push(Diagnostic::InvalidBlueprintValue {
            path: display_path(path),
            expected,
            value: written_value(val),
            span,
        });
        return;
    }
    for (i, elem) in tuple.items().iter().enumerate() {
        let elem_path = format!("{}[{i}]", display_path(path));
        validate_value(
            elem,
            item,
            &elem_path,
            kind,
            span,
            types,
            bindings,
            &mut HashSet::new(),
            errors,
        );
    }
}

#[allow(clippy::too_many_arguments)]
fn validate_value(
    val: &Value,
    schema: &ValueSchema,
    path: &str,
    kind: &str,
    span: Span,
    types: &HashMap<String, MemberSchema>,
    bindings: &Bindings,
    visiting: &mut HashSet<String>,
    errors: &mut Vec<Diagnostic>,
) {
    if tomet_semantics_core::is_placeholder(val) {
        return;
    }
    match schema {
        ValueSchema::Slot(spec) => {
            validate_slot(val, spec, path, kind, span, types, bindings, visiting, errors);
        }
        ValueSchema::Tuple(tuple_schema) => {
            validate_tuple_value(val, tuple_schema, path, kind, span, types, bindings, errors);
        }
        ValueSchema::Literal(expected) => {
            if !matches!(val, Value::Scalar(s) if s == expected) {
                errors.push(Diagnostic::InvalidBlueprintValue {
                    path: display_path(path),
                    expected: format!("`{}`", scalar_spelling(expected)),
                    value: written_value(val),
                    span,
                });
            }
        }
        ValueSchema::LiteralCall { head, args } => {
            if !matches!(val, Value::Constructor(h, a) if h == head && a == args) {
                errors.push(Diagnostic::InvalidBlueprintValue {
                    path: display_path(path),
                    expected: format!("`{head}(...)`"),
                    value: written_value(val),
                    span,
                });
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn validate_slot(
    val: &Value,
    spec: &SlotSpec,
    path: &str,
    kind: &str,
    span: Span,
    types: &HashMap<String, MemberSchema>,
    bindings: &Bindings,
    visiting: &mut HashSet<String>,
    errors: &mut Vec<Diagnostic>,
) {
    if tomet_semantics_core::is_placeholder(val) {
        return;
    }
    let conforms = match &spec.ty {
        SlotType::Builtin(ty) => matches_builtin_type(ty, val),
        SlotType::Named(name) => {
            if !visiting.insert(name.clone()) {
                false
            } else {
                let res = match types.get(name) {
                    Some(MemberSchema::Value(target_val)) => {
                        validate_value(
                            val, target_val, path, kind, span, types, bindings, visiting, errors,
                        );
                        visiting.remove(name);
                        return;
                    }
                    Some(MemberSchema::Scope(_)) => {
                        errors.push(Diagnostic::InvalidBlueprintValue {
                            path: display_path(path),
                            expected: format!("a scope `{{ ... }}` (`{name}`)"),
                            value: written_value(val),
                            span,
                        });
                        visiting.remove(name);
                        return;
                    }
                    None => false,
                };
                visiting.remove(name);
                res
            }
        }
        SlotType::Constructor { namespace, name } => matches!(
            val,
            Value::Constructor(head, _) if matches_constructor(head, namespace, name, bindings)
        ),
        SlotType::Enum(variants) => variants.iter().any(|variant| {
            matches_enum_variant(val, variant, path, kind, span, types, bindings, visiting)
        }),
        SlotType::Tuple(tuple_schema) => {
            validate_tuple_value(val, tuple_schema, path, kind, span, types, bindings, errors);
            return;
        }
        SlotType::List { item, length } => {
            validate_list_value(
                val,
                item,
                *length,
                spec.ty.to_string(),
                path,
                kind,
                span,
                types,
                bindings,
                errors,
            );
            return;
        }
    };
    if !conforms {
        errors.push(Diagnostic::InvalidBlueprintValue {
            path: display_path(path),
            expected: spec.ty.to_string(),
            value: written_value(val),
            span,
        });
    }
}

#[allow(clippy::too_many_arguments)]
fn matches_enum_variant(
    val: &Value,
    variant: &EnumVariant,
    path: &str,
    kind: &str,
    span: Span,
    types: &HashMap<String, MemberSchema>,
    bindings: &Bindings,
    visiting: &mut HashSet<String>,
) -> bool {
    match variant {
        EnumVariant::Literal(expected) => matches!(val, Value::Scalar(s) if s == expected),
        EnumVariant::Named(name) => {
            if !visiting.insert(name.clone()) {
                return false;
            }
            let matched = match types.get(name) {
                Some(MemberSchema::Value(target_val)) => {
                    let mut scratch = Vec::new();
                    validate_value(
                        val,
                        target_val,
                        path,
                        kind,
                        span,
                        types,
                        bindings,
                        visiting,
                        &mut scratch,
                    );
                    scratch.is_empty()
                }
                Some(MemberSchema::Scope(_)) | None => false,
            };
            visiting.remove(name);
            matched
        }
        EnumVariant::Constructor { namespace, name } => matches!(
            val,
            Value::Constructor(head, _) if matches_constructor(head, namespace, name, bindings)
        ),
        EnumVariant::Type(ty) => matches_builtin_type(ty, val),
        EnumVariant::Enum(nested) => nested.iter().any(|v| {
            matches_enum_variant(val, v, path, kind, span, types, bindings, visiting)
        }),
        EnumVariant::Tuple(tuple_schema) => {
            value_matches_tuple_in(val, tuple_schema, path, kind, span, types, bindings)
        }
        EnumVariant::List { item, length } => {
            let mut scratch = Vec::new();
            validate_list_value(
                val,
                item,
                *length,
                variant.to_string(),
                path,
                kind,
                span,
                types,
                bindings,
                &mut scratch,
            );
            scratch.is_empty()
        }
    }
}

fn matches_builtin_type(ty: &Type, val: &Value) -> bool {
    if let Some(id_spec) = tomet_id::IdSpec::new(ty) {
        val.as_scalar()
            .and_then(|s| s.text())
            .is_some_and(|text| id_spec.accepts(&text))
    } else {
        tomet_semantics_core::admits(ty, val).is_ok()
    }
}

fn matches_constructor(head: &str, namespace: &str, name: &str, bindings: &Bindings) -> bool {
    if let Some((written_ns, written_name)) = head.split_once('.') {
        if written_name != name {
            return false;
        }
        if written_ns == namespace {
            return true;
        }
        bindings
            .aliases
            .get(written_ns)
            .is_some_and(|resolved| resolved == namespace)
    } else {
        bindings
            .kind
            .as_ref()
            .is_some_and(|vocab| vocab.namespace == namespace)
            && head == name
    }
}

fn join_path(prefix: &str, key: &str) -> String {
    if prefix.is_empty() {
        key.to_string()
    } else {
        format!("{prefix}.{key}")
    }
}

fn display_path(path: &str) -> String {
    if path.is_empty() {
        "body".to_string()
    } else {
        path.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tomet_semantics::Vocabulary;

    fn parse_ctmt(src: &str) -> Document<Scope> {
        tomet_ast_parser::parse_data_document(src).expect("valid .ctmt")
    }

    fn catasto_vocab() -> Vocabulary {
        let doc = tomet_ast_parser::parse_document(
            r#"::kind(vocabulary)
::vocabulary(catasto)

::constructor(
  git: (
    args: (
      url: (type: string, required: true, positional: 0)
      rev: (type: string)
      root: (type: string)
    )
  )
  upstream: (
    args: (
      name: (type: string, required: true, positional: 0)
      path: (type: string, required: true)
    )
  )
)
"#,
        )
        .expect("valid vocabulary");
        Vocabulary::from_file(&doc).expect("vocabulary")
    }

    #[test]
    fn seat_spec_decodes_builtin_optional_constructor_and_enum() {
        let bp = parse_ctmt(
            r#"::kind(blueprint)
::blueprint(demo)

req_str: <$string>
opt_str: <$string(optional: true)>
def_int: <$int(default: 7)>
opt_list: <$list(string, optional: true)>
ctor: <$catasto.git>
opt_ctor: <$catasto.git(optional: true)>
mode: <$enum(catasto.upstream, "follow", "copy", int, optional: true)>
"#,
        );
        let schema = extract_ctmt_blueprint_schema(&bp).expect("schema");
        assert_eq!(schema.target_kind, "demo");
        assert_eq!(schema.body.fixed.len(), 7);

        assert!(!schema.body.fixed[0].1.optional);
        assert!(schema.body.fixed[1].1.optional);
        assert!(schema.body.fixed[2].1.optional); // has default
        assert!(schema.body.fixed[3].1.optional);
        assert!(!schema.body.fixed[4].1.optional);
        assert!(schema.body.fixed[5].1.optional);
        assert!(schema.body.fixed[6].1.optional);

        assert!(matches!(
            &schema.body.fixed[4].1.schema,
            MemberSchema::Value(ValueSchema::Slot(SlotSpec {
                ty: SlotType::Constructor { namespace, name },
                optional: false,
                ..
            })) if namespace == "catasto" && name == "git"
        ));

        assert!(matches!(
            &schema.body.fixed[6].1.schema,
            MemberSchema::Value(ValueSchema::Slot(SlotSpec {
                ty: SlotType::Enum(variants),
                optional: true,
                ..
            })) if variants.len() == 4
        ));
    }

    #[test]
    fn validates_catasto_style_blueprint_and_target_data() {
        let vocab = catasto_vocab();
        let bp = parse_ctmt(
            r#"::kind(blueprint)
::blueprint(catasto)
::use(catasto)

::upstream(<$string>: <$catasto.git>)

<$string>: <$enum(catasto.upstream, "follow", "copy")>
"#,
        );
        let bp_bindings = Bindings::for_document(&bp, [vocab.clone()]);
        let bp_errors = validate_ctmt_blueprint(&bp, &bp_bindings);
        assert!(bp_errors.is_empty(), "blueprint errors: {bp_errors:?}");

        let doc = parse_ctmt(
            r#"::kind(catasto)
::use(catasto)

::upstream(
  commonfiles: catasto.git("https://github.com/tomet-lang/commonfiles.git", rev: main)
)

".editorconfig": catasto.upstream(commonfiles, path: ".editorconfig")
"LICENSE": "follow"
"#,
        );
        let doc_bindings = Bindings::for_document(&doc, [vocab]);
        let errors = validate_ctmt_against_blueprint(&doc, &bp, &doc_bindings);
        assert!(errors.is_empty(), "expected no errors, got: {errors:?}");
    }

    #[test]
    fn blueprint_self_check_reports_unknown_constructors_and_bad_seats() {
        let vocab = catasto_vocab();

        let bad_ns = parse_ctmt(
            r#"::kind(blueprint)
::blueprint(catasto)

repo: <$missing.git>
"#,
        );
        let bindings = Bindings::for_document(&bad_ns, [vocab.clone()]);
        let errs = validate_ctmt_blueprint(&bad_ns, &bindings);
        assert!(
            matches!(
                errs.as_slice(),
                [Diagnostic::UnknownConstructor { unbound_namespace: Some(ns), .. }] if ns == "missing"
            ),
            "{errs:?}"
        );

        let bad_ctor = parse_ctmt(
            r#"::kind(blueprint)
::blueprint(catasto)
::use(catasto)

repo: <$catasto.svn>
"#,
        );
        let bindings = Bindings::for_document(&bad_ctor, [vocab.clone()]);
        let errs = validate_ctmt_blueprint(&bad_ctor, &bindings);
        assert!(
            matches!(
                errs.as_slice(),
                [Diagnostic::UnknownConstructor { unbound_namespace: None, name, .. }] if name == "catasto.svn"
            ),
            "{errs:?}"
        );

        let bad_seat = parse_ctmt(
            r#"::kind(blueprint)
::blueprint(catasto)

mode: <$enum()>
"#,
        );
        let bindings = Bindings::for_document(&bad_seat, [vocab]);
        let errs = validate_ctmt_blueprint(&bad_seat, &bindings);
        assert!(
            matches!(errs.as_slice(), [Diagnostic::InvalidTypeSlot { .. }]),
            "{errs:?}"
        );
    }

    #[test]
    fn reports_missing_header_attr_and_invalid_attr_value() {
        let vocab = catasto_vocab();
        let bp = parse_ctmt(
            r#"::kind(blueprint)
::blueprint(catasto)
::use(catasto)

::upstream(<$string>: <$catasto.git>)

<$string>: <$string>
"#,
        );

        let missing = parse_ctmt(
            r#"::kind(catasto)
::use(catasto)

foo: "bar"
"#,
        );
        let bindings = Bindings::for_document(&missing, [vocab.clone()]);
        let errs = validate_ctmt_against_blueprint(&missing, &bp, &bindings);
        assert!(
            matches!(
                errs.as_slice(),
                [Diagnostic::MissingRequiredHeaderAttr { name, kind, .. }]
                if name == "upstream" && kind == "catasto"
            ),
            "{errs:?}"
        );

        let bad_val = parse_ctmt(
            r#"::kind(catasto)
::use(catasto)
::upstream(commonfiles: "not-a-git-call")

foo: "bar"
"#,
        );
        let bindings = Bindings::for_document(&bad_val, [vocab]);
        let errs = validate_ctmt_against_blueprint(&bad_val, &bp, &bindings);
        assert!(
            matches!(
                errs.as_slice(),
                [Diagnostic::InvalidBlueprintValue { path, .. }] if path == "::upstream.commonfiles"
            ),
            "{errs:?}"
        );
    }

    #[test]
    fn optional_header_attr_may_be_omitted() {
        let vocab = catasto_vocab();
        let bp = parse_ctmt(
            r#"::kind(blueprint)
::blueprint(catasto)
::use(catasto)

::upstream(<$string(optional: true)>: <$catasto.git>)

<$string>: <$string>
"#,
        );
        let doc = parse_ctmt("::kind(catasto)\n\nfoo: \"bar\"\n");
        let bindings = Bindings::for_document(&doc, [vocab]);
        let errs = validate_ctmt_against_blueprint(&doc, &bp, &bindings);
        assert!(errs.is_empty(), "{errs:?}");
    }

    #[test]
    fn closed_map_rejects_unknown_and_missing_keys_and_invalid_enum() {
        let vocab = catasto_vocab();
        let bp = parse_ctmt(
            r#"::kind(blueprint)
::blueprint(project)
::use(catasto)

name: <$string>
mode: <$enum("follow", "copy")>
note: <$string(optional: true)>
"#,
        );

        let bad = parse_ctmt(
            r#"::kind(project)

mode: "invalid"
extra: 123
"#,
        );
        let bindings = Bindings::for_document(&bad, [vocab]);
        let errs = validate_ctmt_against_blueprint(&bad, &bp, &bindings);
        assert_eq!(errs.len(), 3, "{errs:?}");
        assert!(matches!(
            &errs[0],
            Diagnostic::MissingRequiredKey { key, kind, .. } if key == "name" && kind == "project"
        ));
        assert!(matches!(
            &errs[1],
            Diagnostic::InvalidBlueprintValue { path, .. } if path == "mode"
        ));
        assert!(matches!(
            &errs[2],
            Diagnostic::UnknownKey { key, kind, .. } if key == "extra" && kind == "project"
        ));
    }

    #[test]
    fn nested_fixed_and_dynamic_keys_and_lists_and_typed_dynamic_keys() {
        let bp = parse_ctmt(
            r#"::kind(blueprint)
::blueprint(nested)

tags: (<$int>)
repo: (
  url: <$string>
  rev: <$string(optional: true)>
  <$string>: <$int>
)
ports: (
  <$int>: <$string>
)
"#,
        );

        let ok = parse_ctmt(
            r#"::kind(nested)

tags: (1, 2)
repo: (
  url: "https://example.com"
  stars: 10
)
ports: (
  8080: "http"
)
"#,
        );
        let bindings = Bindings::default();
        let errs = validate_ctmt_against_blueprint(&ok, &bp, &bindings);
        assert!(errs.is_empty(), "{errs:?}");

        let bad = parse_ctmt(
            r#"::kind(nested)

tags: (1, "two")
repo: (
  stars: "not-int"
)
ports: (
  not_an_int: "http"
)
"#,
        );
        let errs = validate_ctmt_against_blueprint(&bad, &bp, &bindings);
        assert_eq!(errs.len(), 4, "{errs:?}");
        assert!(matches!(
            &errs[0],
            Diagnostic::InvalidBlueprintValue { path, .. } if path == "tags[1]"
        ));
        assert!(matches!(
            &errs[1],
            Diagnostic::MissingRequiredKey { key, .. } if key == "repo.url"
        ));
        assert!(matches!(
            &errs[2],
            Diagnostic::InvalidBlueprintValue { path, .. } if path == "repo.stars"
        ));
        assert!(matches!(
            &errs[3],
            Diagnostic::InvalidBlueprintValue { path, .. } if path == "ports.not_an_int (key)"
        ));
    }

    fn catasto_extended_vocab() -> Vocabulary {
        let doc = tomet_ast_parser::parse_document(
            r#"::kind(vocabulary)
::vocabulary(catasto)

::constructor(
  git: (
    args: (
      url: (type: string, required: true, positional: 0)
      rev: (type: string)
    )
  )
  upstream: (
    args: (
      name: (type: string, required: true, positional: 0)
      path: (type: string, required: true)
    )
  )
  local: (
    args: (
      path: (type: string, required: true, positional: 0)
    )
  )
  repo: (
    args: (
      path: (type: string, required: true, positional: 0)
    )
  )
)
"#,
        )
        .expect("valid vocabulary");
        Vocabulary::from_file(&doc).expect("vocabulary")
    }

    #[test]
    fn validates_mixed_positional_and_named_tuple_in_value_position() {
        let vocab = catasto_extended_vocab();
        let bp = parse_ctmt(
            r#"::kind(blueprint)
::blueprint(catasto)
::use(catasto)

opt_exec: (<$catasto.git>, executable: <$bool(optional: true)>)
req_exec: (<$catasto.git>, executable: <$bool>)
tags: (<$string>)
empty: ()
"#,
        );

        let ok = parse_ctmt(
            r#"::kind(catasto)
::use(catasto)

opt_exec: (catasto.git("https://example.com/a.git"), executable: true)
req_exec: (catasto.git("https://example.com/b.git"), executable: false)
tags: ("a", "b")
empty: ()
"#,
        );
        let bindings = Bindings::for_document(&ok, [vocab.clone()]);
        let errs = validate_ctmt_against_blueprint(&ok, &bp, &bindings);
        assert!(errs.is_empty(), "{errs:?}");

        // Optional named key omitted on mixed tuple.
        let ok_omitted = parse_ctmt(
            r#"::kind(catasto)
::use(catasto)

opt_exec: (catasto.git("https://example.com/a.git"),)
req_exec: (catasto.git("https://example.com/b.git"), executable: true)
tags: ()
empty: ()
"#,
        );
        let errs = validate_ctmt_against_blueprint(&ok_omitted, &bp, &bindings);
        assert!(errs.is_empty(), "{errs:?}");

        // Errors: missing required key, unknown key, wrong positional type, wrong element in list, non-empty for empty tuple.
        let bad = parse_ctmt(
            r#"::kind(catasto)
::use(catasto)

opt_exec: ("not-git", extra: true)
req_exec: (catasto.git("https://example.com/b.git"),)
tags: (none)
empty: ("non-empty")
"#,
        );
        let errs = validate_ctmt_against_blueprint(&bad, &bp, &bindings);
        assert_eq!(errs.len(), 5, "{errs:?}");
        assert!(matches!(
            &errs[0],
            Diagnostic::InvalidBlueprintValue { path, .. } if path == "opt_exec[0]"
        ));
        assert!(matches!(
            &errs[1],
            Diagnostic::UnknownKey { key, .. } if key == "opt_exec.extra"
        ));
        assert!(matches!(
            &errs[2],
            Diagnostic::MissingRequiredKey { key, .. } if key == "req_exec.executable"
        ));
        assert!(matches!(
            &errs[3],
            Diagnostic::InvalidBlueprintValue { path, .. } if path == "tags[0]"
        ));
        assert!(matches!(
            &errs[4],
            Diagnostic::InvalidBlueprintValue { path, .. } if path == "empty"
        ));

        let bad_count_and_named_type = parse_ctmt(
            r#"::kind(catasto)
::use(catasto)

opt_exec: (catasto.git("https://example.com/a.git"), "extra-pos", executable: "yes")
req_exec: (catasto.git("https://example.com/b.git"), executable: true)
tags: ("a")
empty: ()
"#,
        );
        let errs = validate_ctmt_against_blueprint(&bad_count_and_named_type, &bp, &bindings);
        assert_eq!(errs.len(), 2, "{errs:?}");
        assert!(matches!(
            &errs[0],
            Diagnostic::InvalidBlueprintValue { path, .. } if path == "opt_exec"
        ));
        assert!(matches!(
            &errs[1],
            Diagnostic::InvalidBlueprintValue { path, .. } if path == "opt_exec.executable"
        ));
    }

    #[test]
    fn validates_nested_enum_and_seq_tuple_inside_enum() {
        let vocab = catasto_extended_vocab();
        let bp = parse_ctmt(
            r#"::kind(blueprint)
::blueprint(catasto)
::use(catasto)

<$string>: <$enum(
  catasto.repo,
  enum(catasto.git, catasto.upstream, catasto.local),
  (enum(catasto.git, catasto.upstream, catasto.local), executable: bool(optional: true))
)>
"#,
        );
        let bp_bindings = Bindings::for_document(&bp, [vocab.clone()]);
        let bp_errs = validate_ctmt_blueprint(&bp, &bp_bindings);
        assert!(bp_errs.is_empty(), "blueprint errors: {bp_errs:?}");

        let ok = parse_ctmt(
            r#"::kind(catasto)
::use(catasto)

repo_entry: catasto.repo("vendor/foo")
upstream_entry: catasto.upstream(commonfiles, path: ".editorconfig")
local_entry: catasto.local("shared/base")
tuple_with_exec: (catasto.upstream(commonfiles, path: "bin/run"), executable: true)
tuple_without_exec: (catasto.local("bin/tool"),)
"#,
        );
        let doc_bindings = Bindings::for_document(&ok, [vocab]);
        let errs = validate_ctmt_against_blueprint(&ok, &bp, &doc_bindings);
        assert!(errs.is_empty(), "expected no errors, got: {errs:?}");

        let bad = parse_ctmt(
            r#"::kind(catasto)
::use(catasto)

bad_first_slot: (catasto.repo("vendor/foo"), executable: true)
bad_unknown_key: (catasto.upstream(commonfiles, path: "a"), unknown: true)
bad_exec_type: (catasto.upstream(commonfiles, path: "a"), executable: "yes")
"#,
        );
        let errs = validate_ctmt_against_blueprint(&bad, &bp, &doc_bindings);
        assert_eq!(errs.len(), 3, "{errs:?}");
        assert!(matches!(
            &errs[0],
            Diagnostic::InvalidBlueprintValue { path, .. } if path == "bad_first_slot"
        ));
        assert!(matches!(
            &errs[1],
            Diagnostic::InvalidBlueprintValue { path, .. } if path == "bad_unknown_key"
        ));
        assert!(matches!(
            &errs[2],
            Diagnostic::InvalidBlueprintValue { path, .. } if path == "bad_exec_type"
        ));
    }

    #[test]
    fn validates_required_named_key_inside_enum_seq_tuple() {
        let vocab = catasto_extended_vocab();
        let bp = parse_ctmt(
            r#"::kind(blueprint)
::blueprint(catasto)
::use(catasto)

entry: <$enum(catasto.repo, (catasto.upstream, executable: bool))>
"#,
        );

        let ok = parse_ctmt(
            r#"::kind(catasto)
::use(catasto)

entry: (catasto.upstream(commonfiles, path: "bin/run"), executable: true)
"#,
        );
        let bindings = Bindings::for_document(&ok, [vocab]);
        assert!(validate_ctmt_against_blueprint(&ok, &bp, &bindings).is_empty());

        let missing_req = parse_ctmt(
            r#"::kind(catasto)
::use(catasto)

entry: (catasto.upstream(commonfiles, path: "bin/run"),)
"#,
        );
        let errs = validate_ctmt_against_blueprint(&missing_req, &bp, &bindings);
        assert!(
            matches!(
                errs.as_slice(),
                [Diagnostic::InvalidBlueprintValue { path, .. }] if path == "entry"
            ),
            "{errs:?}"
        );
    }

    #[test]
    fn validates_zone_style_optional_enum_of_string_or_list_of_string() {
        let bp = parse_ctmt(
            r#"::kind(blueprint)
::blueprint(zone)

zones: <$enum(string, list(string), optional: true)>
"#,
        );
        let bindings = Bindings::default();

        let omitted = parse_ctmt("::kind(zone)\n\n");
        assert!(validate_ctmt_against_blueprint(&omitted, &bp, &bindings).is_empty());

        let as_str = parse_ctmt("::kind(zone)\n\nzones: \"work\"\n");
        assert!(validate_ctmt_against_blueprint(&as_str, &bp, &bindings).is_empty());

        let as_list = parse_ctmt("::kind(zone)\n\nzones: (\"work\", \"home\")\n");
        assert!(validate_ctmt_against_blueprint(&as_list, &bp, &bindings).is_empty());

        let invalid = parse_ctmt("::kind(zone)\n\nzones: (\"work\", none)\n");
        let errs = validate_ctmt_against_blueprint(&invalid, &bp, &bindings);
        assert!(
            matches!(
                errs.as_slice(),
                [Diagnostic::InvalidBlueprintValue { path, .. }] if path == "zones"
            ),
            "{errs:?}"
        );
    }

    #[test]
    fn blueprint_self_check_catches_unknown_constructors_inside_nested_enum_and_seq() {
        let vocab = catasto_extended_vocab();
        let bp = parse_ctmt(
            r#"::kind(blueprint)
::blueprint(catasto)
::use(catasto)

entry: <$enum(
  catasto.repo,
  enum(catasto.git, catasto.missing_nested),
  (enum(catasto.upstream, missing_ns.ctor), flag: catasto.missing_named(optional: true))
)>
"#,
        );
        let bindings = Bindings::for_document(&bp, [vocab]);
        let errs = validate_ctmt_blueprint(&bp, &bindings);
        assert_eq!(errs.len(), 3, "{errs:?}");
        assert!(matches!(
            &errs[0],
            Diagnostic::UnknownConstructor { name, unbound_namespace: None, .. }
            if name == "catasto.missing_nested"
        ));
        assert!(matches!(
            &errs[1],
            Diagnostic::UnknownConstructor { name, unbound_namespace: Some(ns), .. }
            if name == "missing_ns.ctor" && ns == "missing_ns"
        ));
        assert!(matches!(
            &errs[2],
            Diagnostic::UnknownConstructor { name, unbound_namespace: None, .. }
            if name == "catasto.missing_named"
        ));
    }

    #[test]
    fn optional_nested_tuples_allow_omitting_nested_sections_and_empty_body() {
        let bp = parse_ctmt(
            r#"::kind(blueprint)
::blueprint(site-config)
::flag()
::extra(infobox: (enable: <$bool(optional: true)>))

ui: (
  infobox: (
    enable: <$bool(optional: true)>
    title: <$string(default: "Note")>
  )
  strings: (
    read_more: <$string(optional: true)>
    back: <$string(optional: true)>
  )
  markers: (
    enable: <$bool(optional: true)>
    custom: (
      <$string(optional: true)>: <$string>
    )
  )
)
empty_section: ()
"#,
        );
        let schema = extract_ctmt_blueprint_schema(&bp).expect("schema");
        assert!(schema.header_attrs[0].optional);
        assert!(schema.header_attrs[1].optional);
        assert!(schema.body.fixed[0].1.optional); // ui
        assert!(schema.body.fixed[1].1.optional); // empty_section
        assert!(schema.body.is_all_optional());

        let bindings = Bindings::default();
        let empty_body = parse_ctmt("::kind(site-config)\n");
        assert!(
            validate_ctmt_against_blueprint(&empty_body, &bp, &bindings).is_empty(),
            "empty body should satisfy all-optional nested tuples"
        );

        let partial = parse_ctmt(
            r#"::kind(site-config)

ui: (
  infobox: ()
  markers: (
    enable: true
    custom: (
      star: "*"
    )
  )
)
"#,
        );
        let errs = validate_ctmt_against_blueprint(&partial, &bp, &bindings);
        assert!(errs.is_empty(), "{errs:?}");

        // Dotted keys create nested scopes (`Member::Scope`), so they do not satisfy
        // a closed tuple schema (`ui: (...)`), and instead require a scope schema (`ui { ... }`).
        let dotted = parse_ctmt(
            r#"::kind(site-config)

ui.infobox.enable: false
ui.strings.read_more: "More"
empty_section: ()
"#,
        );
        let errs = validate_ctmt_against_blueprint(&dotted, &bp, &bindings);
        assert!(
            matches!(errs.as_slice(), [Diagnostic::InvalidBlueprintValue { path, .. }] if path == "ui"),
            "dotted scope should be rejected where blueprint expects a closed tuple: {errs:?}"
        );

        let scope_bp = parse_ctmt(
            r#"::kind(blueprint)
::blueprint(site-config)

ui {
  infobox {
    enable: <$bool(optional: true)>
    title: <$string(default: "Note")>
  }
  strings {
    read_more: <$string(optional: true)>
    back: <$string(optional: true)>
  }
  markers {
    enable: <$bool(optional: true)>
    custom {
      <$string(optional: true)>: <$string>
    }
  }
}
empty_section: ()
"#,
        );
        let scope_errs = validate_ctmt_against_blueprint(&dotted, &scope_bp, &bindings);
        assert!(scope_errs.is_empty(), "{scope_errs:?}");

        // Conversely, a closed tuple (`ui: (...)`) does not satisfy a scope schema (`ui { ... }`).
        let tuple_vs_scope_errs = validate_ctmt_against_blueprint(&partial, &scope_bp, &bindings);
        assert!(
            matches!(
                tuple_vs_scope_errs.as_slice(),
                [Diagnostic::InvalidBlueprintValue { path, .. }] if path == "ui"
            ),
            "closed tuple should be rejected where blueprint expects a scope: {tuple_vs_scope_errs:?}"
        );
    }

    #[test]
    fn optional_nested_tuples_still_validate_contents_when_present() {
        let bp = parse_ctmt(
            r#"::kind(blueprint)
::blueprint(site-config)

ui: (
  infobox: (
    enable: <$bool(optional: true)>
  )
  strings: (
    back: <$string(optional: true)>
  )
  markers: (
    custom: (
      <$string(optional: true)>: (
        symbol: <$string>
        label: <$string(optional: true)>
      )
    )
  )
)
empty_section: ()
"#,
        );
        let bindings = Bindings::default();

        let bad = parse_ctmt(
            r#"::kind(site-config)

ui: (
  infobox: (
    enable: "yes"
    typo: true
  )
  strings: 42
  markers: (
    custom: (
      star: (
        label: "Star"
      )
    )
  )
)
empty_section: ("unexpected")
"#,
        );
        let errs = validate_ctmt_against_blueprint(&bad, &bp, &bindings);
        assert_eq!(errs.len(), 5, "{errs:?}");
        assert!(matches!(
            &errs[0],
            Diagnostic::InvalidBlueprintValue { path, .. } if path == "ui.infobox.enable"
        ));
        assert!(matches!(
            &errs[1],
            Diagnostic::UnknownKey { key, .. } if key == "ui.infobox.typo"
        ));
        assert!(matches!(
            &errs[2],
            Diagnostic::InvalidBlueprintValue { path, .. } if path == "ui.strings"
        ));
        assert!(matches!(
            &errs[3],
            Diagnostic::MissingRequiredKey { key, .. } if key == "ui.markers.custom.star.symbol"
        ));
        assert!(matches!(
            &errs[4],
            Diagnostic::InvalidBlueprintValue { path, .. } if path == "empty_section"
        ));
    }

    #[test]
    fn nested_tuple_with_required_key_reports_missing_required_key_when_omitted() {
        let bp = parse_ctmt(
            r#"::kind(blueprint)
::blueprint(site-config)

ui: (
  infobox: (
    enable: <$bool(optional: true)>
  )
  theme: (
    name: <$string>
    accent: <$string(optional: true)>
  )
)
plugins: (
  registry: (
    <$string>: <$string>
  )
)
lists: (
  tags: (<$string>)
)
"#,
        );
        let bindings = Bindings::default();

        let empty_body = parse_ctmt("::kind(site-config)\n");
        let errs = validate_ctmt_against_blueprint(&empty_body, &bp, &bindings);
        assert_eq!(errs.len(), 3, "{errs:?}");
        assert!(matches!(
            &errs[0],
            Diagnostic::MissingRequiredKey { key, .. } if key == "ui"
        ));
        assert!(matches!(
            &errs[1],
            Diagnostic::MissingRequiredKey { key, .. } if key == "plugins"
        ));
        assert!(matches!(
            &errs[2],
            Diagnostic::MissingRequiredKey { key, .. } if key == "lists"
        ));

        let missing_inner_sections = parse_ctmt(
            r#"::kind(site-config)

ui: (
  infobox: (
    enable: true
  )
)
plugins: ()
lists: ()
"#,
        );
        let errs = validate_ctmt_against_blueprint(&missing_inner_sections, &bp, &bindings);
        assert_eq!(errs.len(), 3, "{errs:?}");
        assert!(matches!(
            &errs[0],
            Diagnostic::MissingRequiredKey { key, .. } if key == "ui.theme"
        ));
        assert!(matches!(
            &errs[1],
            Diagnostic::MissingRequiredKey { key, .. } if key == "plugins.registry"
        ));
        assert!(matches!(
            &errs[2],
            Diagnostic::MissingRequiredKey { key, .. } if key == "lists.tags"
        ));

        let missing_leaf = parse_ctmt(
            r#"::kind(site-config)

ui: (
  theme: ()
)
plugins: (
  registry: ()
)
lists: (
  tags: ()
)
"#,
        );
        let errs = validate_ctmt_against_blueprint(&missing_leaf, &bp, &bindings);
        assert_eq!(errs.len(), 1, "{errs:?}");
        assert!(matches!(
            &errs[0],
            Diagnostic::MissingRequiredKey { key, .. } if key == "ui.theme.name"
        ));

        let ok = parse_ctmt(
            r#"::kind(site-config)

ui: (
  theme: (
    name: "dark"
  )
)
plugins: (
  registry: (
    core: "https://example.com"
  )
)
lists: (
  tags: ("docs")
)
"#,
        );
        assert!(validate_ctmt_against_blueprint(&ok, &bp, &bindings).is_empty());
    }

    #[test]
    fn trailing_optional_nested_tuple_in_positional_tuple_may_be_omitted() {
        let bp = parse_ctmt(
            r#"::kind(blueprint)
::blueprint(demo)

rule: (<$string>, (strict: <$bool(optional: true)>))
"#,
        );
        let bindings = Bindings::default();

        let omitted = parse_ctmt("::kind(demo)\n\nrule: (\"alpha\")\n");
        assert!(validate_ctmt_against_blueprint(&omitted, &bp, &bindings).is_empty());

        let present_ok = parse_ctmt("::kind(demo)\n\nrule: (\"alpha\", (strict: true))\n");
        assert!(validate_ctmt_against_blueprint(&present_ok, &bp, &bindings).is_empty());

        let present_bad = parse_ctmt("::kind(demo)\n\nrule: (\"alpha\", (strict: \"no\"))\n");
        let errs = validate_ctmt_against_blueprint(&present_bad, &bp, &bindings);
        assert!(
            matches!(
                errs.as_slice(),
                [Diagnostic::InvalidBlueprintValue { path, .. }] if path == "rule[1].strict"
            ),
            "{errs:?}"
        );
    }

    #[test]
    fn scope_formatted_blueprint_with_nested_scopes_and_dynamic_keys_roundtrips() {
        let shelf_vocab = Vocabulary::from_file(
            &tomet_ast_parser::parse_document(
                r#"::kind(vocabulary)
::vocabulary(shelf)

::constructor(
  icon: (args: (glyph: (type: string, required: true, positional: 0)))
  text: (args: (label: (type: string, required: true, positional: 0)))
)
"#,
            )
            .expect("valid vocabulary"),
        )
        .expect("vocabulary");

        let bp = parse_ctmt(
            r#"::kind(blueprint)
::blueprint(shelf-config)
::use(shelf)

book {
  title: <$string(optional: true)>
  lang: <$string(optional: true)>
}
ui {
  markers {
    enable: <$bool(optional: true)>
    custom {
      <$string(optional: true)>: <$enum(string, shelf.icon, shelf.text)>
    }
  }
}
empty_section {}
"#,
        );

        let bp_bindings = Bindings::for_document(&bp, [shelf_vocab.clone()]);
        let bp_errs = validate_ctmt_blueprint(&bp, &bp_bindings);
        assert!(
            bp_errs.is_empty(),
            "blueprint self-check errors: {bp_errs:?}"
        );

        let schema = extract_ctmt_blueprint_schema(&bp).expect("schema");
        assert_eq!(schema.target_kind, "shelf-config");
        assert!(schema.body.is_all_optional());

        let valid_scope_doc = parse_ctmt(
            r#"::kind(shelf-config)
::use(shelf)

book {
  title: "Notes"
}
ui {
  markers {
    enable: true
    custom {
      star: shelf.icon("*")
      bullet: "-"
      badge: shelf.text("NEW")
    }
  }
}
empty_section {}
"#,
        );
        let doc_bindings = Bindings::for_document(&valid_scope_doc, [shelf_vocab.clone()]);
        let valid_errs = validate_ctmt_against_blueprint(&valid_scope_doc, &bp, &doc_bindings);
        assert!(valid_errs.is_empty(), "{valid_errs:?}");

        let valid_empty_doc = parse_ctmt("::kind(shelf-config)\n");
        assert!(
            validate_ctmt_against_blueprint(&valid_empty_doc, &bp, &Bindings::default()).is_empty()
        );

        let invalid_doc = parse_ctmt(
            r#"::kind(shelf-config)
::use(shelf)

book {
  unknown_field: "x"
}
ui {
  markers {
    enable: "yes"
    custom {
      star: ("bad")
    }
  }
}
empty_section: ("unexpected")
"#,
        );
        let invalid_bindings = Bindings::for_document(&invalid_doc, [shelf_vocab]);
        let errs = validate_ctmt_against_blueprint(&invalid_doc, &bp, &invalid_bindings);
        assert_eq!(errs.len(), 4, "{errs:?}");
        assert!(matches!(
            &errs[0],
            Diagnostic::UnknownKey { key, .. } if key == "book.unknown_field"
        ));
        assert!(matches!(
            &errs[1],
            Diagnostic::InvalidBlueprintValue { path, .. } if path == "ui.markers.enable"
        ));
        assert!(matches!(
            &errs[2],
            Diagnostic::InvalidBlueprintValue { path, .. } if path == "ui.markers.custom.star"
        ));
        assert!(matches!(
            &errs[3],
            Diagnostic::InvalidBlueprintValue { path, .. } if path == "empty_section"
        ));
    }

    #[test]
    fn dynamic_scope_key_and_dotted_dynamic_key_validate_target_scopes() {
        let bp_block = parse_ctmt(
            r#"::kind(blueprint)
::blueprint(plugins)

<$string> {
  enable: <$bool>
  priority: <$int(optional: true)>
}
"#,
        );
        let bp_dotted = parse_ctmt(
            r#"::kind(blueprint)
::blueprint(plugins)

<$string>.enable: <$bool>
<$string>.priority: <$int(optional: true)>
"#,
        );

        for bp in [&bp_block, &bp_dotted] {
            let bp_errs = validate_ctmt_blueprint(bp, &Bindings::default());
            assert!(bp_errs.is_empty(), "blueprint errors: {bp_errs:?}");

            let schema = extract_ctmt_blueprint_schema(bp).expect("schema");
            assert!(matches!(
                &schema.body.dynamic,
                Some((_, MemberSchema::Scope(map))) if map.fixed.len() == 2
            ));

            let valid = parse_ctmt(
                r#"::kind(plugins)

search {
  enable: true
  priority: 10
}
toc.enable: false
"#,
            );
            let errs = validate_ctmt_against_blueprint(&valid, bp, &Bindings::default());
            assert!(errs.is_empty(), "expected no errors, got: {errs:?}");

            let invalid = parse_ctmt(
                r#"::kind(plugins)

search {
  enable: "yes"
  extra: 1
}
flat: "not-a-scope"
"#,
            );
            let errs = validate_ctmt_against_blueprint(&invalid, bp, &Bindings::default());
            assert_eq!(errs.len(), 3, "{errs:?}");
            assert!(matches!(
                &errs[0],
                Diagnostic::InvalidBlueprintValue { path, .. } if path == "search.enable"
            ));
            assert!(matches!(
                &errs[1],
                Diagnostic::UnknownKey { key, .. } if key == "search.extra"
            ));
            assert!(matches!(
                &errs[2],
                Diagnostic::InvalidBlueprintValue { path, .. } if path == "flat"
            ));
        }
    }

    #[test]
    fn validates_full_catasto_recursive_blueprint_and_rejects_bad_entries() {
        let vocab = catasto_extended_vocab();
        let bp = parse_ctmt(
            r#"::kind(blueprint)
::blueprint(catasto)
::use(catasto)

::type(
  entry: <$enum(
    catasto.repo,
    catasto.git,
    catasto.upstream,
    catasto.local,
    "follow",
    "copy",
    (enum(catasto.git, catasto.upstream, catasto.local), executable: bool(optional: true))
  )>
  dir {
    <$string(optional: true)>: <$enum(entry, dir)>
  }
  patterns: <$list(string)>
)

::upstream(<$string(optional: true)>: <$catasto.git>)
::ignore(<$patterns(optional: true)>)

<$string>: <$enum(entry, dir)>
"#,
        );
        let bp_bindings = Bindings::for_document(&bp, [vocab.clone()]);
        let bp_errs = validate_ctmt_blueprint(&bp, &bp_bindings);
        assert!(bp_errs.is_empty(), "blueprint errors: {bp_errs:?}");

        let valid = parse_ctmt(
            r#"::kind(catasto)
::use(catasto)

::upstream(
  commonfiles: catasto.git("https://github.com/tomet-lang/commonfiles.git", rev: main)
)

".editorconfig": catasto.upstream(commonfiles, path: ".editorconfig")
"LICENSE": "follow"
bin {
  deploy: (catasto.upstream(commonfiles, path: "bin/deploy"), executable: true)
  nested {
    deep {
      script: catasto.local("scripts/run.sh")
    }
    empty {}
  }
}
"#,
        );
        let valid_bindings = Bindings::for_document(&valid, [vocab.clone()]);
        let errs = validate_ctmt_against_blueprint(&valid, &bp, &valid_bindings);
        assert!(errs.is_empty(), "expected no errors, got: {errs:?}");

        let invalid = parse_ctmt(
            r#"::kind(catasto)
::use(catasto)

bin {
  nested {
    bad_entry: 12345
  }
}
"#,
        );
        let invalid_bindings = Bindings::for_document(&invalid, [vocab]);
        let errs = validate_ctmt_against_blueprint(&invalid, &bp, &invalid_bindings);
        assert!(
            matches!(
                errs.as_slice(),
                [Diagnostic::InvalidBlueprintValue { path, .. }] if path == "bin.nested.bad_entry"
            ),
            "expected pinpoint error at bin.nested.bad_entry, got: {errs:?}"
        );
    }

    #[test]
    fn type_decl_rejects_builtin_collisions_duplicates_and_slot_keys() {
        let builtin_collision = parse_ctmt(
            r#"::kind(blueprint)
::blueprint(demo)

::type(
  string: <$int>
  enum: <$int>
)

x: <$string>
"#,
        );
        let errs = validate_ctmt_blueprint(&builtin_collision, &Bindings::default());
        assert_eq!(errs.len(), 2, "{errs:?}");
        assert!(matches!(
            &errs[0],
            Diagnostic::InvalidDefinition { attribute: "type", name, reason, .. }
            if name == "string" && reason.contains("built-in")
        ));
        assert!(matches!(
            &errs[1],
            Diagnostic::InvalidDefinition { attribute: "type", name, reason, .. }
            if name == "enum" && reason.contains("built-in")
        ));

        let dup = parse_ctmt(
            r#"::kind(blueprint)
::blueprint(demo)

::type(foo: <$string>)
::type(foo: <$int>)

x: <$foo>
"#,
        );
        let errs = validate_ctmt_blueprint(&dup, &Bindings::default());
        assert!(
            matches!(
                errs.as_slice(),
                [Diagnostic::InvalidDefinition { attribute: "type", name, reason, .. }]
                if name == "foo" && reason.contains("duplicate")
            ),
            "{errs:?}"
        );

        let slot_key = parse_ctmt(
            r#"::kind(blueprint)
::blueprint(demo)

::type(<$string>: <$int>)

x: <$int>
"#,
        );
        let errs = validate_ctmt_blueprint(&slot_key, &Bindings::default());
        assert!(
            matches!(
                errs.as_slice(),
                [Diagnostic::InvalidDefinition { attribute: "type", reason, .. }]
                if reason.contains("plain name")
            ),
            "{errs:?}"
        );
    }

    #[test]
    fn kind_checking_rejects_scope_types_in_value_only_positions() {
        for (label, src) in [
            (
                "list of scope",
                "::kind(blueprint)\n::blueprint(demo)\n::type(dir { x: <$string> })\nitems: <$list(dir)>\n",
            ),
            (
                "dynamic map key of scope",
                "::kind(blueprint)\n::blueprint(demo)\n::type(dir { x: <$string> })\n<$dir>: <$string>\n",
            ),
            (
                "positional tuple item of scope",
                "::kind(blueprint)\n::blueprint(demo)\n::type(dir { x: <$string> })\npair: (<$dir>, <$int>)\n",
            ),
            (
                "default on scope",
                "::kind(blueprint)\n::blueprint(demo)\n::type(dir { x: <$string> })\nd: <$dir(default: \"x\")>\n",
            ),
            (
                "list of member-union",
                "::kind(blueprint)\n::blueprint(demo)\n::type(dir { x: <$string> }, node: <$enum(string, dir)>)\nitems: <$list(node)>\n",
            ),
        ] {
            let bp = parse_ctmt(src);
            let errs = validate_ctmt_blueprint(&bp, &Bindings::default());
            assert!(
                errs.iter().any(|e| matches!(e, Diagnostic::InvalidTypeSlot { .. })),
                "{label}: expected InvalidTypeSlot, got {errs:?}"
            );
        }

        // Member positions accept Scope and Member-union types cleanly.
        let ok = parse_ctmt(
            r#"::kind(blueprint)
::blueprint(demo)
::type(
  dir { x: <$string> }
  node: <$enum(string, dir)>
)

fixed_dir: <$dir>
fixed_node: <$node>
<$string>: <$enum(string, dir)>
"#,
        );
        let errs = validate_ctmt_blueprint(&ok, &Bindings::default());
        assert!(errs.is_empty(), "expected no errors, got: {errs:?}");
    }

    #[test]
    fn inhabitedness_check_rejects_uninhabited_cycles_and_accepts_terminating_recursions() {
        for (label, src) in [
            (
                "nested required scope cycle",
                "::kind(blueprint)\n::blueprint(demo)\n::type(a { b { x: <$a> } })\nx: <$a>\n",
            ),
            (
                "direct self alias",
                "::kind(blueprint)\n::blueprint(demo)\n::type(a: <$a>)\nx: <$a>\n",
            ),
            (
                "mutual alias cycle",
                "::kind(blueprint)\n::blueprint(demo)\n::type(a: <$b>, b: <$a>)\nx: <$a>\n",
            ),
            (
                "non-empty list cycle",
                "::kind(blueprint)\n::blueprint(demo)\n::type(a: <$list(a, length: 1)>)\nx: <$a>\n",
            ),
            (
                "required dynamic key cycle",
                "::kind(blueprint)\n::blueprint(demo)\n::type(dir { <$string>: <$dir> })\nx: <$dir>\n",
            ),
        ] {
            let bp = parse_ctmt(src);
            let errs = validate_ctmt_blueprint(&bp, &Bindings::default());
            assert!(
                errs.iter().any(|e| matches!(
                    e,
                    Diagnostic::InvalidDefinition { attribute: "type", reason, .. }
                    if reason.contains("no finite instance")
                )),
                "{label}: expected uninhabited error, got {errs:?}"
            );
        }

        for (label, src) in [
            (
                "optional dynamic key recursive dir",
                "::kind(blueprint)\n::blueprint(demo)\n::type(entry: <$string>, dir { <$string(optional: true)>: <$enum(entry, dir)> })\n<$string>: <$enum(entry, dir)>\n",
            ),
            (
                "optional field recursive scope",
                "::kind(blueprint)\n::blueprint(demo)\n::type(a { b: <$a(optional: true)> })\nx: <$a>\n",
            ),
            (
                "enum with base case",
                "::kind(blueprint)\n::blueprint(demo)\n::type(a: <$enum(string, a)>)\nx: <$a>\n",
            ),
            (
                "unbounded list recursion",
                "::kind(blueprint)\n::blueprint(demo)\n::type(a: <$list(a)>)\nx: <$a>\n",
            ),
            (
                "zero-length list recursion",
                "::kind(blueprint)\n::blueprint(demo)\n::type(a: <$list(a, length: 0)>)\nx: <$a>\n",
            ),
            (
                "required dynamic key with base case variant",
                "::kind(blueprint)\n::blueprint(demo)\n::type(dir { <$string>: <$enum(string, dir)> })\nx: <$dir>\n",
            ),
        ] {
            let bp = parse_ctmt(src);
            let errs = validate_ctmt_blueprint(&bp, &Bindings::default());
            assert!(errs.is_empty(), "{label}: expected no errors, got {errs:?}");
        }
    }

    #[test]
    fn validates_custom_list_of_named_type_and_checks_type_def_constructors() {
        let vocab = catasto_vocab();
        let bp = parse_ctmt(
            r#"::kind(blueprint)
::blueprint(demo)
::use(catasto)
::type(
  item: <$enum("a", "b", catasto.git)>
  pair: <$list(item, length: 2)>
)

items: <$list(item)>
pair: <$pair>
"#,
        );
        let bp_bindings = Bindings::for_document(&bp, [vocab.clone()]);
        assert!(validate_ctmt_blueprint(&bp, &bp_bindings).is_empty());

        let valid = parse_ctmt(
            r#"::kind(demo)
::use(catasto)

items: ("a", catasto.git("https://example.com/repo.git"))
pair: ("a", "b")
"#,
        );
        let doc_bindings = Bindings::for_document(&valid, [vocab.clone()]);
        let errs = validate_ctmt_against_blueprint(&valid, &bp, &doc_bindings);
        assert!(errs.is_empty(), "{errs:?}");

        let invalid = parse_ctmt(
            r#"::kind(demo)
::use(catasto)

items: ("a", 99)
pair: ("a")
"#,
        );
        let errs = validate_ctmt_against_blueprint(&invalid, &bp, &doc_bindings);
        assert_eq!(errs.len(), 2, "{errs:?}");
        assert!(matches!(
            &errs[0],
            Diagnostic::InvalidBlueprintValue { path, .. } if path == "items[1]"
        ));
        assert!(matches!(
            &errs[1],
            Diagnostic::InvalidBlueprintValue { path, .. } if path == "pair"
        ));

        // Unknown constructor inside `::type(...)` is caught by `validate_ctmt_blueprint`.
        let bad_ctor_bp = parse_ctmt(
            r#"::kind(blueprint)
::blueprint(demo)
::use(catasto)
::type(entry: <$catasto.missing>)

x: <$entry>
"#,
        );
        let bad_bindings = Bindings::for_document(&bad_ctor_bp, [vocab]);
        let errs = validate_ctmt_blueprint(&bad_ctor_bp, &bad_bindings);
        assert!(
            matches!(
                errs.as_slice(),
                [Diagnostic::UnknownConstructor { name, .. }] if name == "catasto.missing"
            ),
            "{errs:?}"
        );
    }
}
