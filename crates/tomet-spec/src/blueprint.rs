//! Cotomet blueprint (`.blueprint.ctmt`) schema builders, AST conversion, and rendering.
//!
//! Provides span-free schema types ([`CtmtBlueprintSpec`], [`TypeDefSpec`], [`HeaderAttrSpec`],
//! [`ScopeSpec`], [`MemberSpec`], [`TupleSpec`], [`ValueSpec`], [`SeatExpr`], [`EnumVariantExpr`])
//! so Rust tools can declare target `.ctmt` schemas ergonomically in code and emit deterministically
//! formatted `.blueprint.ctmt` files via [`render`] or [`to_ast`].

use tomet_ast::{Attribute, Document, EntryKey, Expr, ExprKind, Member, Scope, Tuple, TypeSlot, Value};
use tomet_config::PrinterConfig;
use tomet_scalar::Scalar;
use tomet_spelling::{is_bare_key, key_text, scalar_spelling, scope_head_text};
use tomet_tree::attribute_new;

use crate::util::dummy;

/// Maximum inline entry count and character width before a nested tuple formats across lines.
const INLINE_TUPLE_MAX_ENTRIES: usize = 2;
const INLINE_TUPLE_MAX_WIDTH: usize = 80;

/// Schema definition for a `.blueprint.ctmt` document (`::kind(blueprint)` + `::blueprint(<target>)`).
#[derive(Debug, Clone, PartialEq)]
pub struct CtmtBlueprintSpec {
    pub target_kind: String,
    pub uses: Vec<String>,
    pub type_defs: Vec<TypeDefSpec>,
    pub header_attrs: Vec<HeaderAttrSpec>,
    pub body: ScopeSpec,
}

impl CtmtBlueprintSpec {
    /// Creates an empty blueprint schema targeting `target_kind`.
    pub fn new(target_kind: impl Into<String>) -> Self {
        Self {
            target_kind: target_kind.into(),
            uses: Vec::new(),
            type_defs: Vec::new(),
            header_attrs: Vec::new(),
            body: ScopeSpec::new(),
        }
    }

    /// Appends a `::use(<namespace>)` declaration to the blueprint header.
    pub fn use_vocab(mut self, namespace: impl Into<String>) -> Self {
        self.uses.push(namespace.into());
        self
    }

    /// Appends a local `::type(...)` definition to the blueprint header.
    pub fn type_def(mut self, type_def: TypeDefSpec) -> Self {
        self.type_defs.push(type_def);
        self
    }

    /// Appends a custom `::<name>(...)` header attribute schema.
    pub fn header_attr(mut self, attr: HeaderAttrSpec) -> Self {
        self.header_attrs.push(attr);
        self
    }

    /// Sets the top-level body scope schema of the blueprint.
    pub fn body(mut self, body: ScopeSpec) -> Self {
        self.body = body;
        self
    }
}

/// Local type definition (`::type(name: ...)` or `::type(name { ... })`) in a `.blueprint.ctmt` header.
#[derive(Debug, Clone, PartialEq)]
pub struct TypeDefSpec {
    pub name: String,
    pub body: MemberSpec,
    pub comments: Vec<String>,
}

impl TypeDefSpec {
    /// Creates a local type definition from any [`MemberSpec`].
    pub fn new(name: impl Into<String>, body: impl Into<MemberSpec>) -> Self {
        Self {
            name: name.into(),
            body: body.into(),
            comments: Vec::new(),
        }
    }

    /// Creates a value type definition (`::type(name: <value>)`).
    pub fn value(name: impl Into<String>, value: impl Into<ValueSpec>) -> Self {
        Self::new(name, MemberSpec::value(value))
    }

    /// Creates a scope type definition (`::type(name { ... })`).
    pub fn scope(name: impl Into<String>, scope: ScopeSpec) -> Self {
        Self::new(name, MemberSpec::scope(scope))
    }

    /// Appends a single `//` doc comment line emitted immediately above this declaration.
    pub fn comment(mut self, comment: impl Into<String>) -> Self {
        self.comments.push(comment.into());
        self
    }

    /// Appends multiple `//` doc comment lines emitted immediately above this declaration.
    pub fn comments(mut self, comments: impl IntoIterator<Item = impl Into<String>>) -> Self {
        self.comments.extend(comments.into_iter().map(Into::into));
        self
    }
}

/// Custom header attribute schema (`::<name>(...)`) in a `.blueprint.ctmt` header.
#[derive(Debug, Clone, PartialEq)]
pub struct HeaderAttrSpec {
    pub name: String,
    pub value: ValueSpec,
    pub comments: Vec<String>,
}

impl HeaderAttrSpec {
    /// Creates a header attribute schema for `::<name>(...)`.
    pub fn new(name: impl Into<String>, value: impl Into<ValueSpec>) -> Self {
        Self {
            name: name.into(),
            value: value.into(),
            comments: Vec::new(),
        }
    }

    /// Appends a single `//` doc comment line emitted immediately above this declaration.
    pub fn comment(mut self, comment: impl Into<String>) -> Self {
        self.comments.push(comment.into());
        self
    }

    /// Appends multiple `//` doc comment lines emitted immediately above this declaration.
    pub fn comments(mut self, comments: impl IntoIterator<Item = impl Into<String>>) -> Self {
        self.comments.extend(comments.into_iter().map(Into::into));
        self
    }
}

/// Schema for a keyed cotomet scope (`{ ... }` or the top-level document body).
///
/// Entries may be fixed named bindings (`key: value` or `key { ... }`) and/or a dynamic
/// type-slot binding (`<$key>: value` or `<$key> { ... }`).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ScopeSpec {
    pub fixed: Vec<(String, MemberSpec)>,
    pub dynamic: Option<(SeatExpr, MemberSpec)>,
}

impl ScopeSpec {
    /// Creates an empty scope schema `{}`.
    pub fn new() -> Self {
        Self::default()
    }

    /// Alias for [`ScopeSpec::new`] representing the empty scope `{}`.
    pub fn empty() -> Self {
        Self::default()
    }

    /// Appends a fixed named member (`key: value` or `key { ... }`) to this scope.
    pub fn fixed(mut self, key: impl Into<String>, member: impl Into<MemberSpec>) -> Self {
        self.fixed.push((key.into(), member.into()));
        self
    }

    /// Appends a fixed named nested scope (`key { ... }`) to this scope.
    pub fn fixed_scope(mut self, key: impl Into<String>, scope: ScopeSpec) -> Self {
        self.fixed.push((key.into(), MemberSpec::scope(scope)));
        self
    }

    /// Sets the dynamic key member (`<$key>: value` or `<$key> { ... }`) for this scope.
    pub fn dynamic(mut self, key: SeatExpr, member: impl Into<MemberSpec>) -> Self {
        self.dynamic = Some((key, member.into()));
        self
    }

    /// Sets a dynamic nested scope member (`<$key> { ... }`) for this scope.
    pub fn dynamic_scope(mut self, key: SeatExpr, scope: ScopeSpec) -> Self {
        self.dynamic = Some((key, MemberSpec::scope(scope)));
        self
    }

    /// Returns `true` when there are neither fixed nor dynamic entries.
    pub fn is_empty(&self) -> bool {
        self.fixed.is_empty() && self.dynamic.is_none()
    }
}

/// A keyed binding inside a [`ScopeSpec`], [`TupleSpec`], or [`TypeDefSpec`]:
/// either a closed value (`key: ...`) or an open scope (`key { ... }`).
#[derive(Debug, Clone, PartialEq)]
pub enum MemberSpec {
    /// A closed value bound with `key: value` or `<$key>: value`.
    Value(ValueSpec),
    /// An open scope opened with `key { ... }` or `<$key> { ... }`.
    Scope(Box<ScopeSpec>),
}

impl MemberSpec {
    /// Wraps a [`ValueSpec`] as a [`MemberSpec::Value`].
    pub fn value(value: impl Into<ValueSpec>) -> Self {
        Self::Value(value.into())
    }

    /// Wraps a [`ScopeSpec`] as a [`MemberSpec::Scope`].
    pub fn scope(scope: ScopeSpec) -> Self {
        Self::Scope(Box::new(scope))
    }
}

impl From<ValueSpec> for MemberSpec {
    fn from(value: ValueSpec) -> Self {
        Self::Value(value)
    }
}

impl From<SeatExpr> for MemberSpec {
    fn from(seat: SeatExpr) -> Self {
        Self::Value(ValueSpec::Seat(seat))
    }
}

impl From<TupleSpec> for MemberSpec {
    fn from(tuple: TupleSpec) -> Self {
        Self::Value(ValueSpec::Tuple(Box::new(tuple)))
    }
}

impl From<Scalar> for MemberSpec {
    fn from(scalar: Scalar) -> Self {
        Self::Value(ValueSpec::Literal(scalar))
    }
}

impl From<ScopeSpec> for MemberSpec {
    fn from(scope: ScopeSpec) -> Self {
        Self::Scope(Box::new(scope))
    }
}

/// Schema for a cotomet tuple `(...)` — maps, lists, positional tuples, or mixed tuples.
///
/// - Empty `()`: `positional` empty, `fixed` empty, `dynamic` is `None`.
/// - Homogeneous 0+ list `(S)`: single item in `positional`, `fixed` empty, `dynamic` is `None`.
/// - Keyed map: `positional` empty, `fixed` and/or `dynamic` populated.
/// - Positional or mixed tuple: `positional` items followed by `fixed` (and optionally `dynamic`).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct TupleSpec {
    pub positional: Vec<ValueSpec>,
    pub fixed: Vec<(String, MemberSpec)>,
    pub dynamic: Option<(SeatExpr, MemberSpec)>,
}

impl TupleSpec {
    /// Creates an empty tuple schema `()`.
    pub fn new() -> Self {
        Self::default()
    }

    /// Alias for [`TupleSpec::new`] representing the empty tuple `()`.
    pub fn empty() -> Self {
        Self::default()
    }

    /// Creates an empty map schema ready for [`TupleSpec::fixed`] and [`TupleSpec::dynamic`].
    pub fn map() -> Self {
        Self::default()
    }

    /// Creates a homogeneous 0+ list schema `(item)`.
    pub fn list(item: impl Into<ValueSpec>) -> Self {
        Self {
            positional: vec![item.into()],
            fixed: Vec::new(),
            dynamic: None,
        }
    }

    /// Creates a positional tuple schema from an iterator of item schemas.
    pub fn tuple(positional: impl IntoIterator<Item = ValueSpec>) -> Self {
        Self {
            positional: positional.into_iter().collect(),
            fixed: Vec::new(),
            dynamic: None,
        }
    }

    /// Appends a positional slot schema to this tuple.
    pub fn positional(mut self, item: impl Into<ValueSpec>) -> Self {
        self.positional.push(item.into());
        self
    }

    /// Appends a fixed named member (`key: value` or `key { ... }`) to this tuple or map.
    pub fn fixed(mut self, key: impl Into<String>, member: impl Into<MemberSpec>) -> Self {
        self.fixed.push((key.into(), member.into()));
        self
    }

    /// Appends a fixed named scope (`key { ... }`) to this tuple or map.
    pub fn fixed_scope(mut self, key: impl Into<String>, scope: ScopeSpec) -> Self {
        self.fixed.push((key.into(), MemberSpec::scope(scope)));
        self
    }

    /// Sets the dynamic key member (`<$key>: value` or `<$key> { ... }`) for this map.
    pub fn dynamic(mut self, key: SeatExpr, member: impl Into<MemberSpec>) -> Self {
        self.dynamic = Some((key, member.into()));
        self
    }

    /// Sets a dynamic scope member (`<$key> { ... }`) for this map.
    pub fn dynamic_scope(mut self, key: SeatExpr, scope: ScopeSpec) -> Self {
        self.dynamic = Some((key, MemberSpec::scope(scope)));
        self
    }

    /// Returns `true` when there are no positional, fixed, or dynamic entries.
    pub fn is_empty(&self) -> bool {
        self.positional.is_empty() && self.fixed.is_empty() && self.dynamic.is_none()
    }
}

/// Any value constraint inside a `.blueprint.ctmt` schema.
#[derive(Debug, Clone, PartialEq)]
pub enum ValueSpec {
    /// A `<$...>` type seat constraint.
    Seat(SeatExpr),
    /// A tuple, list, or map schema `(...)`.
    Tuple(Box<TupleSpec>),
    /// A literal scalar constant.
    Literal(Scalar),
}

impl ValueSpec {
    /// Wraps a [`SeatExpr`] as a [`ValueSpec::Seat`].
    pub fn seat(seat: SeatExpr) -> Self {
        Self::Seat(seat)
    }

    /// Wraps a [`TupleSpec`] as a [`ValueSpec::Tuple`].
    pub fn tuple(tuple: TupleSpec) -> Self {
        Self::Tuple(Box::new(tuple))
    }

    /// Wraps a [`Scalar`] as a [`ValueSpec::Literal`].
    pub fn literal(scalar: Scalar) -> Self {
        Self::Literal(scalar)
    }

    /// Creates a literal text [`ValueSpec::Literal`].
    pub fn text(text: impl Into<String>) -> Self {
        Self::Literal(Scalar::Text(text.into()))
    }
}

impl From<SeatExpr> for ValueSpec {
    fn from(seat: SeatExpr) -> Self {
        Self::Seat(seat)
    }
}

impl From<TupleSpec> for ValueSpec {
    fn from(tuple: TupleSpec) -> Self {
        Self::Tuple(Box::new(tuple))
    }
}

impl From<Scalar> for ValueSpec {
    fn from(scalar: Scalar) -> Self {
        Self::Literal(scalar)
    }
}

/// An argument passed to a built-in type inside a type seat (`<$list(string, length: 6)>`).
#[derive(Debug, Clone, PartialEq)]
pub struct TypeArg {
    pub name: Option<String>,
    pub value: TypeArgValue,
}

impl TypeArg {
    /// Creates a positional type argument.
    pub fn positional(value: impl Into<TypeArgValue>) -> Self {
        Self {
            name: None,
            value: value.into(),
        }
    }

    /// Creates a named type argument (`name: value`).
    pub fn named(name: impl Into<String>, value: impl Into<TypeArgValue>) -> Self {
        Self {
            name: Some(name.into()),
            value: value.into(),
        }
    }

    /// Creates `optional: <bool>`.
    pub fn optional(optional: bool) -> Self {
        Self::named("optional", Scalar::Bool(optional))
    }

    /// Creates `default: <value>`.
    pub fn default_value(value: impl Into<TypeArgValue>) -> Self {
        Self::named("default", value)
    }
}

/// The value of a [`TypeArg`].
#[derive(Debug, Clone, PartialEq)]
pub enum TypeArgValue {
    /// A scalar literal (`true`, `6`, `"abc"`, `auto`, `none`).
    Literal(Scalar),
    /// A built-in type name or nested type call (`string`, `list(string)`).
    Type { name: String, args: Vec<TypeArg> },
    /// A sequence literal (`("a", "b")`), e.g. for `list(..., default: ("a", "b"))`.
    Seq(Vec<TypeArgValue>),
}

impl TypeArgValue {
    /// References a bare built-in type by name (e.g. `string`, `int`).
    pub fn ty(name: impl Into<String>) -> Self {
        Self::Type {
            name: name.into(),
            args: Vec::new(),
        }
    }

    /// References a parameterized built-in type (e.g. `list(string)`).
    pub fn type_with(name: impl Into<String>, args: impl IntoIterator<Item = TypeArg>) -> Self {
        Self::Type {
            name: name.into(),
            args: args.into_iter().collect(),
        }
    }

    /// Wraps a [`Scalar`] literal.
    pub fn literal(scalar: Scalar) -> Self {
        Self::Literal(scalar)
    }

    /// Wraps a text literal.
    pub fn text(s: impl Into<String>) -> Self {
        Self::Literal(Scalar::Text(s.into()))
    }

    /// Wraps a sequence of argument values.
    pub fn seq(items: impl IntoIterator<Item = TypeArgValue>) -> Self {
        Self::Seq(items.into_iter().collect())
    }
}

impl From<Scalar> for TypeArgValue {
    fn from(scalar: Scalar) -> Self {
        Self::Literal(scalar)
    }
}

/// Type expression inside a `<$...>` seat.
#[derive(Debug, Clone, PartialEq)]
pub enum SeatExpr {
    /// A built-in Tomet type (`string`, `bool(optional: true)`, `list(string, length: 6)`).
    Builtin { name: String, args: Vec<TypeArg> },
    /// A reference to a locally declared `::type(...)` name (`entry`, `dir(optional: true)`).
    Named {
        name: String,
        optional: bool,
        default: Option<Scalar>,
    },
    /// A namespaced vocabulary constructor (`catasto.git`, `catasto.git(optional: true)`).
    Constructor {
        namespace: String,
        name: String,
        optional: bool,
        default: Option<Scalar>,
    },
    /// An `enum(...)` union of allowed variants.
    Enum {
        variants: Vec<EnumVariantExpr>,
        optional: bool,
        default: Option<Scalar>,
    },
    /// A homogeneous list constraint (`list(string)`, `list(entry)`, `list(catasto.git, length: 2)`).
    List {
        item: Box<SeatExpr>,
        length: Option<usize>,
        optional: bool,
        default: Option<TypeArgValue>,
    },
    /// A positional and/or named tuple schema (`(catasto.git, executable: bool(optional: true))`).
    ///
    /// Note: dynamic (`<$type>: ...`) map keys and scope entries cannot appear inside a `<$...>`
    /// seat tuple; use [`ValueSpec::Tuple`] or [`ScopeSpec`] instead.
    Tuple(Box<TupleSpec>),
}

impl SeatExpr {
    /// Creates a bare built-in type seat (`<$name>`).
    pub fn builtin(name: impl Into<String>) -> Self {
        Self::Builtin {
            name: name.into(),
            args: Vec::new(),
        }
    }

    /// Creates a parameterized built-in type seat (`<$name(args...)>`).
    pub fn builtin_with(name: impl Into<String>, args: impl IntoIterator<Item = TypeArg>) -> Self {
        Self::Builtin {
            name: name.into(),
            args: args.into_iter().collect(),
        }
    }

    /// Creates a reference to a locally declared `::type(...)` name (`<$name>`).
    pub fn named(name: impl Into<String>) -> Self {
        Self::Named {
            name: name.into(),
            optional: false,
            default: None,
        }
    }

    /// Shorthand for `<$string>`.
    pub fn string() -> Self {
        Self::builtin("string")
    }

    /// Shorthand for `<$bool>`.
    pub fn bool() -> Self {
        Self::builtin("bool")
    }

    /// Shorthand for `<$int>`.
    pub fn int() -> Self {
        Self::builtin("int")
    }

    /// Shorthand for `<$float>`.
    pub fn float() -> Self {
        Self::builtin("float")
    }

    /// Shorthand for `<$date>`.
    pub fn date() -> Self {
        Self::builtin("date")
    }

    /// Shorthand for `<$datetime>`.
    pub fn datetime() -> Self {
        Self::builtin("datetime")
    }

    /// Shorthand for `<$uuid>`.
    pub fn uuid() -> Self {
        Self::builtin("uuid")
    }

    /// Shorthand for `<$list(<item>)>` with a [`TypeArgValue`] item type.
    pub fn list(item: impl Into<TypeArgValue>) -> Self {
        Self::builtin_with("list", [TypeArg::positional(item)])
    }

    /// Creates a homogeneous list seat (`<$list(<item>)>`) for any item [`SeatExpr`]
    /// (built-in type, local `::type` name, constructor, enum, tuple, or nested list).
    pub fn list_of(item: SeatExpr) -> Self {
        Self::List {
            item: Box::new(item),
            length: None,
            optional: false,
            default: None,
        }
    }

    /// Creates a fixed-length homogeneous list seat (`<$list(<item>, length: <length>)>`).
    pub fn list_of_len(item: SeatExpr, length: usize) -> Self {
        Self::List {
            item: Box::new(item),
            length: Some(length),
            optional: false,
            default: None,
        }
    }

    /// Creates a namespaced constructor seat (`<$namespace.name>`).
    pub fn constructor(namespace: impl Into<String>, name: impl Into<String>) -> Self {
        Self::Constructor {
            namespace: namespace.into(),
            name: name.into(),
            optional: false,
            default: None,
        }
    }

    /// Creates an `enum(...)` union seat (`<$enum(variants...)>`).
    pub fn enum_of(variants: impl IntoIterator<Item = EnumVariantExpr>) -> Self {
        Self::Enum {
            variants: variants.into_iter().collect(),
            optional: false,
            default: None,
        }
    }

    /// Creates a tuple seat expression (`(...)`).
    pub fn tuple(tuple: TupleSpec) -> Self {
        Self::Tuple(Box::new(tuple))
    }

    /// Marks this seat as `optional: true`.
    ///
    /// For [`SeatExpr::Tuple`], optionality is determined by every entry being optional.
    pub fn optional(self) -> Self {
        self.with_optional(true)
    }

    /// Sets whether this seat carries `optional: true`.
    pub fn with_optional(mut self, is_optional: bool) -> Self {
        match &mut self {
            Self::Builtin { args, .. } => {
                if is_optional {
                    upsert_named_arg(args, "optional", TypeArgValue::Literal(Scalar::Bool(true)));
                } else {
                    remove_named_arg(args, "optional");
                }
            }
            Self::Named { optional, .. }
            | Self::Constructor { optional, .. }
            | Self::Enum { optional, .. }
            | Self::List { optional, .. } => {
                *optional = is_optional;
            }
            Self::Tuple(_) => {}
        }
        self
    }

    /// Sets `default: <value>` on this seat.
    pub fn default_value(mut self, value: Scalar) -> Self {
        match &mut self {
            Self::Builtin { args, .. } => {
                upsert_named_arg(args, "default", TypeArgValue::Literal(value));
            }
            Self::Named { default, .. }
            | Self::Constructor { default, .. }
            | Self::Enum { default, .. } => {
                *default = Some(value);
            }
            Self::List { default, .. } => {
                *default = Some(TypeArgValue::Literal(value));
            }
            Self::Tuple(_) => {}
        }
        self
    }
}

/// A single allowed alternative inside `enum(...)`.
#[derive(Debug, Clone, PartialEq)]
pub enum EnumVariantExpr {
    /// A literal scalar value (`"follow"`, `42`, `true`, `none`, `auto`).
    Literal(Scalar),
    /// A reference to a locally declared `::type(...)` name (`entry`, `dir`).
    Named(String),
    /// A namespaced constructor (`catasto.git`).
    Constructor { namespace: String, name: String },
    /// A built-in type (`string`, `list(string)`).
    Type { name: String, args: Vec<TypeArg> },
    /// A nested `enum(...)` union.
    Enum(Vec<EnumVariantExpr>),
    /// A positional and/or named tuple (`(catasto.local, executable: bool(optional: true))`).
    Tuple(Box<TupleSpec>),
    /// A homogeneous list (`list(string)`, `list(entry)`, `list(catasto.git)`).
    List {
        item: Box<SeatExpr>,
        length: Option<usize>,
    },
}

impl EnumVariantExpr {
    /// Creates a literal scalar variant.
    pub fn literal(scalar: Scalar) -> Self {
        Self::Literal(scalar)
    }

    /// Creates a quoted string literal variant.
    pub fn text(s: impl Into<String>) -> Self {
        Self::Literal(Scalar::Text(s.into()))
    }

    /// Creates a reference to a locally declared `::type(...)` name (`entry`, `dir`).
    pub fn named(name: impl Into<String>) -> Self {
        Self::Named(name.into())
    }

    /// Creates a namespaced constructor variant (`namespace.name`).
    pub fn constructor(namespace: impl Into<String>, name: impl Into<String>) -> Self {
        Self::Constructor {
            namespace: namespace.into(),
            name: name.into(),
        }
    }

    /// Creates a bare built-in type variant (`string`, `int`, etc.).
    pub fn ty(name: impl Into<String>) -> Self {
        Self::Type {
            name: name.into(),
            args: Vec::new(),
        }
    }

    /// Creates a parameterized built-in type variant (`list(string)`, etc.).
    pub fn type_with(name: impl Into<String>, args: impl IntoIterator<Item = TypeArg>) -> Self {
        Self::Type {
            name: name.into(),
            args: args.into_iter().collect(),
        }
    }

    /// Creates a nested `enum(...)` variant.
    pub fn enum_of(variants: impl IntoIterator<Item = EnumVariantExpr>) -> Self {
        Self::Enum(variants.into_iter().collect())
    }

    /// Creates a tuple variant.
    pub fn tuple(tuple: TupleSpec) -> Self {
        Self::Tuple(Box::new(tuple))
    }

    /// Creates a homogeneous list variant (`list(string)`, `list(entry)`, etc.).
    pub fn list_of(item: SeatExpr) -> Self {
        Self::List {
            item: Box::new(item),
            length: None,
        }
    }

    /// Creates a fixed-length homogeneous list variant (`list(<item>, length: <length>)`).
    pub fn list_of_len(item: SeatExpr, length: usize) -> Self {
        Self::List {
            item: Box::new(item),
            length: Some(length),
        }
    }
}

impl From<Scalar> for EnumVariantExpr {
    fn from(scalar: Scalar) -> Self {
        Self::Literal(scalar)
    }
}

fn upsert_named_arg(args: &mut Vec<TypeArg>, key: &str, value: TypeArgValue) {
    if let Some(existing) = args.iter_mut().find(|arg| arg.name.as_deref() == Some(key)) {
        existing.value = value;
    } else {
        args.push(TypeArg::named(key, value));
    }
}

fn remove_named_arg(args: &mut Vec<TypeArg>, key: &str) {
    args.retain(|arg| arg.name.as_deref() != Some(key));
}

// ---------------------------------------------------------------------------
// AST conversion
// ---------------------------------------------------------------------------

/// Converts a [`CtmtBlueprintSpec`] into a cotomet [`Document<Scope>`] AST with dummy spans.
pub fn to_ast(spec: &CtmtBlueprintSpec) -> Document<Scope> {
    let mut header =
        Vec::with_capacity(2 + spec.uses.len() + spec.type_defs.len() + spec.header_attrs.len());

    header.push(simple_decl("kind", "blueprint"));
    header.push(simple_decl("blueprint", &spec.target_kind));

    for ns in &spec.uses {
        header.push(simple_decl("use", ns));
    }

    for ty in &spec.type_defs {
        let mut decl = attribute_new("type");
        decl.args = Some(
            Tuple::try_from_parts(
                Vec::new(),
                vec![(
                    EntryKey::Name(ty.name.clone()),
                    member_spec_to_ast(&ty.body),
                )],
            )
            .expect("single TypeDefSpec key is unique"),
        );
        header.push(decl);
    }

    for attr in &spec.header_attrs {
        let mut decl = attribute_new(&attr.name);
        let args = match &attr.value {
            ValueSpec::Tuple(tuple) => tuple_spec_to_ast(tuple),
            other => Tuple::from_unnamed([value_spec_to_ast(other)]),
        };
        decl.args = Some(args);
        header.push(decl);
    }

    let body = scope_spec_to_ast(&spec.body);
    Document::new(header, body, dummy())
}

fn simple_decl(name: &str, arg: &str) -> Attribute {
    let mut decl = attribute_new(name);
    decl.args = Some(Tuple::from_unnamed([Value::Scalar(Scalar::Text(
        arg.to_string(),
    ))]));
    decl
}

fn member_spec_to_ast(spec: &MemberSpec) -> Member {
    match spec {
        MemberSpec::Value(val) => Member::Value(value_spec_to_ast(val)),
        MemberSpec::Scope(scope) => Member::Scope(scope_spec_to_ast(scope)),
    }
}

fn scope_spec_to_ast(scope: &ScopeSpec) -> Scope {
    let mut entries =
        Vec::with_capacity(scope.fixed.len() + usize::from(scope.dynamic.is_some()));
    for (key, member) in &scope.fixed {
        entries.push((EntryKey::Name(key.clone()), member_spec_to_ast(member)));
    }
    if let Some((key_seat, member)) = &scope.dynamic {
        entries.push((
            EntryKey::TypeSlot(seat_to_type_seat(key_seat)),
            member_spec_to_ast(member),
        ));
    }
    Scope::from_entries(entries)
}

fn tuple_spec_to_ast(tuple: &TupleSpec) -> Tuple {
    let items: Vec<Value> = tuple.positional.iter().map(value_spec_to_ast).collect();
    let mut bindings = Vec::with_capacity(tuple.fixed.len() + usize::from(tuple.dynamic.is_some()));
    for (key, member) in &tuple.fixed {
        bindings.push((EntryKey::Name(key.clone()), member_spec_to_ast(member)));
    }
    if let Some((key_seat, member)) = &tuple.dynamic {
        bindings.push((
            EntryKey::TypeSlot(seat_to_type_seat(key_seat)),
            member_spec_to_ast(member),
        ));
    }
    Tuple::try_from_parts(items, bindings).expect("TupleSpec keys are unique")
}

fn value_spec_to_ast(spec: &ValueSpec) -> Value {
    match spec {
        // Outside `<$...>`, a standalone tuple cannot be written as `<$(...)>`; emit a cotomet tuple.
        ValueSpec::Seat(SeatExpr::Tuple(tuple)) => Value::Tuple(tuple_spec_to_ast(tuple)),
        ValueSpec::Tuple(tuple) => Value::Tuple(tuple_spec_to_ast(tuple)),
        ValueSpec::Seat(seat) => Value::TypeSlot(seat_to_type_seat(seat)),
        ValueSpec::Literal(scalar) => Value::Scalar(scalar.clone()),
    }
}

fn seat_to_type_seat(seat: &SeatExpr) -> TypeSlot {
    assert!(
        !matches!(seat, SeatExpr::Tuple(_)),
        "a tuple seat cannot be used as a `<$...>` map key or standalone type seat"
    );
    TypeSlot {
        expr: seat_expr_to_interp(seat),
        span: dummy(),
    }
}

fn seat_expr_to_interp(seat: &SeatExpr) -> Expr {
    match seat {
        SeatExpr::Builtin { name, args } => call_or_ident(name, args),
        SeatExpr::Named {
            name,
            optional,
            default,
        } => {
            let callee = ident_expr(name);
            let mut args = Vec::new();
            if *optional {
                args.push(named_interp("optional", literal_interp(Scalar::Bool(true))));
            }
            if let Some(d) = default {
                args.push(named_interp("default", literal_interp(d.clone())));
            }
            if args.is_empty() {
                callee
            } else {
                Expr {
                    kind: ExprKind::Call {
                        callee: Box::new(callee),
                        args,
                    },
                    span: dummy(),
                }
            }
        }
        SeatExpr::Constructor {
            namespace,
            name,
            optional,
            default,
        } => {
            let callee = member_expr(namespace, name);
            let mut args = Vec::new();
            if *optional {
                args.push(named_interp("optional", literal_interp(Scalar::Bool(true))));
            }
            if let Some(d) = default {
                args.push(named_interp("default", literal_interp(d.clone())));
            }
            if args.is_empty() {
                callee
            } else {
                Expr {
                    kind: ExprKind::Call {
                        callee: Box::new(callee),
                        args,
                    },
                    span: dummy(),
                }
            }
        }
        SeatExpr::Enum {
            variants,
            optional,
            default,
        } => {
            let mut args: Vec<Expr> = variants.iter().map(enum_variant_to_interp).collect();
            if *optional {
                args.push(named_interp("optional", literal_interp(Scalar::Bool(true))));
            }
            if let Some(d) = default {
                args.push(named_interp("default", literal_interp(d.clone())));
            }
            Expr {
                kind: ExprKind::Call {
                    callee: Box::new(ident_expr("enum")),
                    args,
                },
                span: dummy(),
            }
        }
        SeatExpr::List {
            item,
            length,
            optional,
            default,
        } => {
            let mut args = vec![seat_expr_to_interp(item)];
            if let Some(len) = length {
                let len_i64 = i64::try_from(*len).expect("list length fits in i64");
                args.push(named_interp("length", literal_interp(Scalar::Int(len_i64))));
            }
            if *optional {
                args.push(named_interp("optional", literal_interp(Scalar::Bool(true))));
            }
            if let Some(d) = default {
                args.push(named_interp("default", type_arg_value_to_interp(d)));
            }
            Expr {
                kind: ExprKind::Call {
                    callee: Box::new(ident_expr("list")),
                    args,
                },
                span: dummy(),
            }
        }
        SeatExpr::Tuple(tuple) => interp_tuple(tuple),
    }
}

fn enum_variant_to_interp(variant: &EnumVariantExpr) -> Expr {
    match variant {
        EnumVariantExpr::Literal(scalar) => literal_interp(scalar.clone()),
        EnumVariantExpr::Named(name) => ident_expr(name),
        EnumVariantExpr::Constructor { namespace, name } => member_expr(namespace, name),
        EnumVariantExpr::Type { name, args } => call_or_ident(name, args),
        EnumVariantExpr::Enum(variants) => Expr {
            kind: ExprKind::Call {
                callee: Box::new(ident_expr("enum")),
                args: variants.iter().map(enum_variant_to_interp).collect(),
            },
            span: dummy(),
        },
        EnumVariantExpr::Tuple(tuple) => interp_tuple(tuple),
        EnumVariantExpr::List { item, length } => {
            let mut args = vec![seat_expr_to_interp(item)];
            if let Some(len) = length {
                let len_i64 = i64::try_from(*len).expect("list length fits in i64");
                args.push(named_interp("length", literal_interp(Scalar::Int(len_i64))));
            }
            Expr {
                kind: ExprKind::Call {
                    callee: Box::new(ident_expr("list")),
                    args,
                },
                span: dummy(),
            }
        }
    }
}

fn interp_tuple(tuple: &TupleSpec) -> Expr {
    assert!(
        tuple.dynamic.is_none(),
        "dynamic (<$type>: ...) keys are only supported in ValueSpec::Tuple, not inside a <$...> seat tuple"
    );
    let mut items = Vec::with_capacity(tuple.positional.len() + tuple.fixed.len());
    for item in &tuple.positional {
        items.push(value_spec_to_interp(item));
    }
    for (key, member) in &tuple.fixed {
        let MemberSpec::Value(val) = member else {
            panic!("scope entries (`{key} {{ ... }}`) are not supported inside a `<$...>` seat tuple");
        };
        items.push(named_interp(key, value_spec_to_interp(val)));
    }
    if items.len() == 1 && matches!(&items[0].kind, ExprKind::NamedArg { .. }) {
        Expr {
            kind: ExprKind::Group(Box::new(items.into_iter().next().unwrap())),
            span: dummy(),
        }
    } else {
        Expr {
            kind: ExprKind::Seq(items),
            span: dummy(),
        }
    }
}

fn value_spec_to_interp(spec: &ValueSpec) -> Expr {
    match spec {
        ValueSpec::Seat(seat) => seat_expr_to_interp(seat),
        ValueSpec::Tuple(tuple) => interp_tuple(tuple),
        ValueSpec::Literal(scalar) => literal_interp(scalar.clone()),
    }
}

fn type_arg_to_interp(arg: &TypeArg) -> Expr {
    let val = type_arg_value_to_interp(&arg.value);
    match &arg.name {
        Some(name) => named_interp(name, val),
        None => val,
    }
}

fn type_arg_value_to_interp(value: &TypeArgValue) -> Expr {
    match value {
        TypeArgValue::Literal(scalar) => literal_interp(scalar.clone()),
        TypeArgValue::Type { name, args } => call_or_ident(name, args),
        TypeArgValue::Seq(items) => Expr {
            kind: ExprKind::Seq(items.iter().map(type_arg_value_to_interp).collect()),
            span: dummy(),
        },
    }
}

fn call_or_ident(name: &str, args: &[TypeArg]) -> Expr {
    let callee = ident_expr(name);
    if args.is_empty() {
        callee
    } else {
        Expr {
            kind: ExprKind::Call {
                callee: Box::new(callee),
                args: args.iter().map(type_arg_to_interp).collect(),
            },
            span: dummy(),
        }
    }
}

fn ident_expr(name: &str) -> Expr {
    Expr {
        kind: ExprKind::Identifier(name.to_string()),
        span: dummy(),
    }
}

fn member_expr(namespace: &str, name: &str) -> Expr {
    Expr {
        kind: ExprKind::Member {
            object: Box::new(ident_expr(namespace)),
            member: name.to_string(),
        },
        span: dummy(),
    }
}

fn literal_interp(scalar: Scalar) -> Expr {
    Expr {
        kind: ExprKind::Literal(scalar),
        span: dummy(),
    }
}

fn named_interp(name: &str, value: Expr) -> Expr {
    Expr {
        kind: ExprKind::NamedArg {
            name: name.to_string(),
            value: Box::new(value),
        },
        span: dummy(),
    }
}

// ---------------------------------------------------------------------------
// Deterministic .blueprint.ctmt rendering
// ---------------------------------------------------------------------------

/// Renders a [`CtmtBlueprintSpec`] into a deterministically formatted `.blueprint.ctmt` string.
pub fn render(spec: &CtmtBlueprintSpec, config: &PrinterConfig) -> String {
    let mut out = String::new();
    let blank_between = config.format.attribute_blank_between.unwrap_or(false);
    let blank_after = config.format.attribute_blank_after.unwrap_or(true);

    let mut header_lines = Vec::new();
    header_lines.push(format!("::kind({})", render_decl_arg("blueprint")));
    header_lines.push(format!(
        "::blueprint({})",
        render_decl_arg(&spec.target_kind)
    ));
    for ns in &spec.uses {
        header_lines.push(format!("::use({})", render_decl_arg(ns)));
    }
    for ty in &spec.type_defs {
        header_lines.push(render_type_def(ty));
    }
    for attr in &spec.header_attrs {
        header_lines.push(render_header_attr(attr));
    }

    for (i, decl) in header_lines.iter().enumerate() {
        if i > 0 && blank_between {
            out.push('\n');
        }
        out.push_str(decl);
        out.push('\n');
    }

    if !spec.body.is_empty() {
        if blank_after {
            out.push('\n');
        }
        render_top_level_body(&spec.body, &mut out);
    }

    tomet_formatter::format_data_source_with_config(&out, config)
}

fn render_decl_arg(text: &str) -> String {
    if is_bare_key(text) {
        text.to_string()
    } else {
        scalar_spelling(&Scalar::Text(text.to_string()))
    }
}

fn render_doc_comments(comments: &[String], out: &mut String) {
    for comment in comments {
        for line in comment.lines() {
            let trimmed = line.trim_end();
            if trimmed.is_empty() {
                out.push_str("//\n");
            } else {
                out.push_str("// ");
                out.push_str(trimmed);
                out.push('\n');
            }
        }
    }
}

fn render_type_def(ty: &TypeDefSpec) -> String {
    let mut out = String::new();
    render_doc_comments(&ty.comments, &mut out);
    out.push_str("::type(");
    out.push_str(&render_fixed_entry(&ty.name, &ty.body, 0));
    out.push(')');
    out
}

fn render_header_attr(attr: &HeaderAttrSpec) -> String {
    let mut out = String::new();
    render_doc_comments(&attr.comments, &mut out);
    out.push_str("::");
    out.push_str(&attr.name);
    out.push('(');
    match &attr.value {
        ValueSpec::Tuple(tuple) => out.push_str(&render_tuple_contents(tuple, 0)),
        other => out.push_str(&render_value_spec(other, 0)),
    }
    out.push(')');
    out
}

fn tuple_len(tuple: &TupleSpec) -> usize {
    tuple.positional.len() + tuple.fixed.len() + usize::from(tuple.dynamic.is_some())
}

fn render_top_level_body(body: &ScopeSpec, out: &mut String) {
    for entry in render_scope_entries(body, 0) {
        out.push_str(&entry);
        out.push('\n');
    }
}

fn render_tuple_contents(tuple: &TupleSpec, indent: usize) -> String {
    if tuple.is_empty() {
        return String::new();
    }

    if tuple_len(tuple) == 1 {
        let single = render_tuple_entries(tuple, indent)
            .into_iter()
            .next()
            .unwrap();
        if single.contains('\n') || should_render_inline(tuple, std::slice::from_ref(&single)) {
            return single;
        }
    }

    let entries = render_tuple_entries(tuple, indent + 1);
    if should_render_inline(tuple, &entries) {
        return entries.join(", ");
    }

    wrap_multiline_block("", "", &entries, indent)
}

fn render_value_spec(spec: &ValueSpec, indent: usize) -> String {
    match spec {
        ValueSpec::Seat(SeatExpr::Tuple(tuple)) => render_tuple_value(tuple, indent),
        ValueSpec::Tuple(tuple) => render_tuple_value(tuple, indent),
        ValueSpec::Seat(seat) => seat_to_type_seat(seat).to_string(),
        ValueSpec::Literal(scalar) => scalar_spelling(scalar),
    }
}

fn render_scope_block(scope: &ScopeSpec, indent: usize) -> String {
    if scope.is_empty() {
        return "{}".to_string();
    }
    let entries = render_scope_entries(scope, indent + 1);
    wrap_multiline_block("{", "}", &entries, indent)
}

fn render_tuple_value(tuple: &TupleSpec, indent: usize) -> String {
    if tuple.is_empty() {
        return "()".to_string();
    }
    let entries = render_tuple_entries(tuple, indent + 1);
    if should_render_inline(tuple, &entries) {
        return format!("({})", entries.join(", "));
    }
    wrap_multiline_block("(", ")", &entries, indent)
}

fn wrap_multiline_block(open: &str, close: &str, entries: &[String], indent: usize) -> String {
    let child_indent = "  ".repeat(indent + 1);
    let close_indent = "  ".repeat(indent);
    let mut out = String::from(open);
    out.push('\n');
    for entry in entries {
        out.push_str(&child_indent);
        out.push_str(entry);
        out.push('\n');
    }
    out.push_str(&close_indent);
    out.push_str(close);
    out
}

fn render_fixed_entry(key: &str, member: &MemberSpec, entry_indent: usize) -> String {
    match member {
        MemberSpec::Scope(scope) => format!(
            "{} {}",
            scope_head_text(key),
            render_scope_block(scope, entry_indent)
        ),
        MemberSpec::Value(val) => format!(
            "{}: {}",
            key_text(key),
            render_value_spec(val, entry_indent)
        ),
    }
}

fn render_dynamic_entry(key_seat: &SeatExpr, member: &MemberSpec, entry_indent: usize) -> String {
    let rendered_key = seat_to_type_seat(key_seat).to_string();
    match member {
        MemberSpec::Scope(scope) => {
            format!("{rendered_key} {}", render_scope_block(scope, entry_indent))
        }
        MemberSpec::Value(val) => {
            format!("{rendered_key}: {}", render_value_spec(val, entry_indent))
        }
    }
}

fn render_scope_entries(scope: &ScopeSpec, entry_indent: usize) -> Vec<String> {
    let mut entries =
        Vec::with_capacity(scope.fixed.len() + usize::from(scope.dynamic.is_some()));
    for (key, member) in &scope.fixed {
        entries.push(render_fixed_entry(key, member, entry_indent));
    }
    if let Some((key_seat, member)) = &scope.dynamic {
        entries.push(render_dynamic_entry(key_seat, member, entry_indent));
    }
    entries
}

fn render_tuple_entries(tuple: &TupleSpec, entry_indent: usize) -> Vec<String> {
    let mut entries = Vec::with_capacity(tuple_len(tuple));
    for item in &tuple.positional {
        entries.push(render_value_spec(item, entry_indent));
    }
    for (key, member) in &tuple.fixed {
        entries.push(render_fixed_entry(key, member, entry_indent));
    }
    if let Some((key_seat, member)) = &tuple.dynamic {
        entries.push(render_dynamic_entry(key_seat, member, entry_indent));
    }
    entries
}

fn should_render_inline(tuple: &TupleSpec, entries: &[String]) -> bool {
    if entries.iter().any(|e| e.contains('\n')) {
        return false;
    }
    if tuple.positional.len() == 1 && tuple.fixed.is_empty() && tuple.dynamic.is_none() {
        return true;
    }
    if entries.len() > INLINE_TUPLE_MAX_ENTRIES {
        return false;
    }
    let width: usize =
        entries.iter().map(|e| e.len()).sum::<usize>() + entries.len().saturating_sub(1) * 2 + 2;
    width <= INLINE_TUPLE_MAX_WIDTH
}

#[cfg(test)]
mod tests {
    use super::*;
    use tomet_semantics::{Bindings, Vocabulary};
    use tomet_validator_blueprint::{
        extract_ctmt_blueprint_schema, validate_ctmt_against_blueprint, validate_ctmt_blueprint,
    };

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

    fn catasto_blueprint_spec() -> CtmtBlueprintSpec {
        let zone_pattern_list = SeatExpr::enum_of([
            EnumVariantExpr::ty("string"),
            EnumVariantExpr::type_with("list", [TypeArg::positional(TypeArgValue::ty("string"))]),
        ])
        .optional();

        let source_variants = EnumVariantExpr::enum_of([
            EnumVariantExpr::constructor("catasto", "git"),
            EnumVariantExpr::constructor("catasto", "upstream"),
            EnumVariantExpr::constructor("catasto", "local"),
        ]);

        let top_level_entry = SeatExpr::enum_of([
            EnumVariantExpr::constructor("catasto", "repo"),
            source_variants.clone(),
            EnumVariantExpr::tuple(
                TupleSpec::new()
                    .positional(ValueSpec::Seat(SeatExpr::enum_of([
                        EnumVariantExpr::constructor("catasto", "git"),
                        EnumVariantExpr::constructor("catasto", "upstream"),
                        EnumVariantExpr::constructor("catasto", "local"),
                    ])))
                    .fixed("executable", SeatExpr::bool().optional()),
            ),
        ]);

        CtmtBlueprintSpec::new("catasto")
            .header_attr(
                HeaderAttrSpec::new(
                    "upstream",
                    TupleSpec::map().dynamic(
                        SeatExpr::string().optional(),
                        SeatExpr::constructor("catasto", "git"),
                    ),
                )
                .comment("Named upstream git repositories."),
            )
            .header_attr(
                HeaderAttrSpec::new(
                    "zone",
                    TupleSpec::map().dynamic(
                        SeatExpr::string().optional(),
                        TupleSpec::map()
                            .fixed("require", zone_pattern_list.clone())
                            .fixed("allow", zone_pattern_list.clone())
                            .fixed("deny", zone_pattern_list.clone())
                            .fixed("ignore", zone_pattern_list.clone())
                            .fixed("recursive", SeatExpr::bool().optional())
                            .fixed("files", zone_pattern_list.clone())
                            .fixed("dirs", zone_pattern_list),
                    ),
                )
                .comment("Zone access and path matching rules."),
            )
            .body(ScopeSpec::new().dynamic(SeatExpr::string(), top_level_entry))
    }

    #[test]
    fn renders_deterministic_catasto_blueprint_and_roundtrips_through_validator() {
        let spec = catasto_blueprint_spec();
        let cfg = PrinterConfig::default();

        let rendered_a = render(&spec, &cfg);
        let rendered_b = render(&spec, &cfg);
        assert_eq!(rendered_a, rendered_b, "rendering must be deterministic");

        assert!(rendered_a.starts_with("::kind(blueprint)\n::blueprint(catasto)\n"));
        assert!(rendered_a.contains("::upstream(<$string(optional: true)>: <$catasto.git>)"));
        assert!(rendered_a.contains("require: <$enum(string, list(string), optional: true)>"));
        assert!(rendered_a.contains("recursive: <$bool(optional: true)>"));

        // 1. Must parse cleanly as a cotomet data file.
        let parsed_bp =
            tomet_ast_parser::parse_data_document(&rendered_a).expect("generated blueprint parses");

        // 2. AST from `to_ast` and parsed AST must extract the exact same schema.
        let ast_bp = to_ast(&spec);
        let schema_from_rendered =
            extract_ctmt_blueprint_schema(&parsed_bp).expect("extract from rendered");
        let schema_from_ast = extract_ctmt_blueprint_schema(&ast_bp).expect("extract from to_ast");
        assert_eq!(schema_from_rendered.target_kind, "catasto");
        assert_eq!(
            schema_from_rendered.header_attrs.len(),
            schema_from_ast.header_attrs.len()
        );
        assert_eq!(
            schema_from_rendered.body.fixed.len(),
            schema_from_ast.body.fixed.len()
        );
        assert_eq!(
            schema_from_rendered.body.dynamic.is_some(),
            schema_from_ast.body.dynamic.is_some()
        );

        // 3. Self-check against catasto vocabulary must report 0 errors.
        let vocab = catasto_vocab();
        let bp_bindings = Bindings::for_document(&parsed_bp, [vocab.clone()]);
        let bp_errors = validate_ctmt_blueprint(&parsed_bp, &bp_bindings);
        assert!(
            bp_errors.is_empty(),
            "blueprint self-check errors: {bp_errors:?}\n{rendered_a}"
        );

        // 4. Realistic valid `catasto.ctmt` manifest validates with 0 errors.
        let valid_manifest = tomet_ast_parser::parse_data_document(
            r#"::kind(catasto)
::use(catasto)
::upstream(
  commonfiles: catasto.git("https://github.com/tomet-lang/commonfiles.git", rev: main)
)
::zone(
  core: (
    require: "crates/*"
    allow: ("crates/*", "tests/*")
    deny: "target/*"
    recursive: true
    files: ("Cargo.toml", "*.rs")
  )
)

".editorconfig": catasto.upstream(commonfiles, path: ".editorconfig")
"vendor/lib": catasto.repo("vendor/lib")
"scripts/check.sh": (catasto.local("shared/check.sh"), executable: true)
"scripts/fmt.sh": (catasto.upstream(commonfiles, path: "scripts/fmt.sh"),)
"#,
        )
        .expect("valid catasto manifest parses");

        let doc_bindings = Bindings::for_document(&valid_manifest, [vocab.clone()]);
        let errs = validate_ctmt_against_blueprint(&valid_manifest, &parsed_bp, &doc_bindings);
        assert!(errs.is_empty(), "manifest validation errors: {errs:?}");

        // 5. Realistic manifest omitting optional `::upstream` & `::zone` also validates cleanly.
        let minimal_manifest = tomet_ast_parser::parse_data_document(
            r#"::kind(catasto)
::use(catasto)

"vendor/lib": catasto.repo("vendor/lib")
"#,
        )
        .expect("minimal manifest parses");
        let min_bindings = Bindings::for_document(&minimal_manifest, [vocab.clone()]);
        assert!(
            validate_ctmt_against_blueprint(&minimal_manifest, &parsed_bp, &min_bindings)
                .is_empty()
        );

        // 6. Invalid manifest entries are caught by the generated blueprint.
        let invalid_manifest = tomet_ast_parser::parse_data_document(
            r#"::kind(catasto)
::use(catasto)
::upstream(commonfiles: "not-a-git-call")
::zone(
  core: (
    require: ("crates/*", none)
    unknown_zone_opt: true
  )
)

"bad_entry": "just-a-string"
"bad_tuple": (catasto.repo("vendor/foo"), executable: true)
"bad_exec": (catasto.local("shared/run.sh"), executable: "yes")
"#,
        )
        .expect("invalid manifest parses");
        let bad_bindings = Bindings::for_document(&invalid_manifest, [vocab]);
        let bad_errs =
            validate_ctmt_against_blueprint(&invalid_manifest, &parsed_bp, &bad_bindings);
        assert_eq!(bad_errs.len(), 6, "expected 6 errors, got: {bad_errs:?}");
    }

    #[test]
    fn renders_single_positional_seat_tuples_and_literals() {
        let spec = CtmtBlueprintSpec::new("demo").use_vocab("catasto").body(
            ScopeSpec::new()
                .fixed("tags", TupleSpec::list(SeatExpr::string()))
                .fixed(
                    "items",
                    TupleSpec::list(SeatExpr::enum_of([
                        EnumVariantExpr::text("a"),
                        EnumVariantExpr::text("b"),
                    ])),
                )
                .fixed(
                    "pair",
                    TupleSpec::tuple([SeatExpr::int().into(), SeatExpr::bool().optional().into()]),
                )
                .fixed(
                    "single_pos_in_enum",
                    SeatExpr::enum_of([
                        EnumVariantExpr::Literal(Scalar::None),
                        EnumVariantExpr::tuple(TupleSpec::list(SeatExpr::string())),
                    ]),
                )
                .fixed(
                    "single_named_in_enum",
                    SeatExpr::enum_of([EnumVariantExpr::tuple(
                        TupleSpec::map().fixed("flag", SeatExpr::bool().optional()),
                    )]),
                )
                .fixed(
                    "version",
                    SeatExpr::builtin_with(
                        "string",
                        [
                            TypeArg::optional(true),
                            TypeArg::default_value(TypeArgValue::text("1.0.0")),
                        ],
                    ),
                )
                .fixed("kind_tag", ValueSpec::Literal(Scalar::Text("v1".into())))
                .fixed("created", SeatExpr::date().default_value(Scalar::Auto))
                .fixed(
                    "labels",
                    SeatExpr::builtin_with(
                        "list",
                        [
                            TypeArg::positional(TypeArgValue::ty("string")),
                            TypeArg::default_value(TypeArgValue::seq([
                                TypeArgValue::text("a"),
                                TypeArgValue::text("b"),
                            ])),
                        ],
                    ),
                ),
        );

        let rendered = render(&spec, &PrinterConfig::default());
        let parsed = tomet_ast_parser::parse_data_document(&rendered).expect("parses");
        let errs = validate_ctmt_blueprint(&parsed, &Bindings::default());
        assert!(errs.is_empty(), "errors: {errs:?}\n{rendered}");

        let ok = tomet_ast_parser::parse_data_document(
            r#"::kind(demo)

tags: ("x", "y")
items: ("a")
pair: (1)
single_pos_in_enum: ("only")
single_named_in_enum: (flag: true)
kind_tag: "v1"
"#,
        )
        .expect("ok parses");
        let doc_errs = validate_ctmt_against_blueprint(&ok, &parsed, &Bindings::default());
        assert!(doc_errs.is_empty(), "doc errors: {doc_errs:?}");
    }

    #[test]
    fn quotes_non_bare_keys_and_target_kinds() {
        let spec = CtmtBlueprintSpec::new("my kind").body(
            ScopeSpec::new()
                .fixed("a/b", SeatExpr::string())
                .fixed("a.tmt", SeatExpr::int())
                .fixed("true", SeatExpr::bool()),
        );
        let rendered = render(&spec, &PrinterConfig::default());
        assert!(rendered.contains("::blueprint(\"my kind\")"));
        assert!(rendered.contains("\"a/b\": <$string>"));
        assert!(rendered.contains("\"a.tmt\": <$int>"));
        let parsed = tomet_ast_parser::parse_data_document(&rendered).expect("parses");
        let schema = extract_ctmt_blueprint_schema(&parsed).expect("extracts");
        assert_eq!(schema.target_kind, "my kind");
        assert_eq!(schema.body.fixed[0].0, "a/b");
        assert_eq!(schema.body.fixed[1].0, "a.tmt");
        assert_eq!(schema.body.fixed[2].0, "true");
    }

    #[test]
    fn seat_tuple_in_value_position_renders_as_valid_cotomet_tuple() {
        let spec = CtmtBlueprintSpec::new("demo").body(
            ScopeSpec::new().fixed(
                "opt",
                ValueSpec::Seat(SeatExpr::tuple(
                    TupleSpec::new()
                        .positional(SeatExpr::int())
                        .fixed("label", SeatExpr::string().optional()),
                )),
            ),
        );
        let rendered = render(&spec, &PrinterConfig::default());
        assert!(rendered.contains("opt: (<$int>, label: <$string(optional: true)>)"));
        let parsed = tomet_ast_parser::parse_data_document(&rendered).expect("parses");
        let errs = validate_ctmt_blueprint(&parsed, &Bindings::default());
        assert!(errs.is_empty(), "errors: {errs:?}");
    }

    #[test]
    fn renders_nested_maps_as_two_space_scope_blocks_and_keeps_positional_tuples() {
        let spec = CtmtBlueprintSpec::new("shelf").use_vocab("shelf").body(
            ScopeSpec::new()
                .fixed_scope(
                    "book",
                    ScopeSpec::new()
                        .fixed("title", SeatExpr::string().optional())
                        .fixed("lang", SeatExpr::string().optional()),
                )
                .fixed_scope(
                    "ui",
                    ScopeSpec::new().fixed_scope(
                        "markers",
                        ScopeSpec::new()
                            .fixed("enable", SeatExpr::bool().optional())
                            .fixed_scope(
                                "custom",
                                ScopeSpec::new().dynamic(
                                    SeatExpr::string().optional(),
                                    SeatExpr::enum_of([
                                        EnumVariantExpr::ty("string"),
                                        EnumVariantExpr::constructor("shelf", "icon"),
                                        EnumVariantExpr::constructor("shelf", "text"),
                                    ]),
                                ),
                            ),
                    ),
                )
                .fixed_scope("empty_section", ScopeSpec::empty())
                .fixed_scope(
                    "a.tmt",
                    ScopeSpec::new().fixed("ok", SeatExpr::bool().optional()),
                )
                .fixed(
                    "value_map",
                    TupleSpec::map().fixed("k", SeatExpr::int()),
                )
                .fixed(
                    "pair",
                    TupleSpec::tuple([SeatExpr::int().into(), SeatExpr::string().into()]),
                )
                .fixed(
                    "mixed",
                    TupleSpec::new()
                        .positional(SeatExpr::string())
                        .fixed("flag", SeatExpr::bool().optional()),
                ),
        );

        let rendered = render(&spec, &PrinterConfig::default());
        let expected = "\
::kind(blueprint)
::blueprint(shelf)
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
\"a.tmt\" {
  ok: <$bool(optional: true)>
}
value_map: (k: <$int>)
pair: (<$int>, <$string>)
mixed: (<$string>, flag: <$bool(optional: true)>)
";
        assert_eq!(rendered, expected);

        let parsed = tomet_ast_parser::parse_data_document(&rendered).expect("parses");
        let schema = extract_ctmt_blueprint_schema(&parsed).expect("extracts");
        let ast_schema = extract_ctmt_blueprint_schema(&to_ast(&spec)).expect("ast extracts");
        assert_eq!(schema.body.fixed.len(), 7);
        assert_eq!(ast_schema.body.fixed.len(), 7);
        assert_eq!(schema.body.fixed[2].0, "empty_section");
        assert_eq!(schema.body.fixed[3].0, "a.tmt");
        assert!(matches!(
            schema.body.fixed[0].1.schema,
            tomet_validator_blueprint::MemberSchema::Scope(_)
        ));
        assert!(matches!(
            schema.body.fixed[4].1.schema,
            tomet_validator_blueprint::MemberSchema::Value(
                tomet_validator_blueprint::ValueSchema::Tuple(_)
            )
        ));
        assert!(matches!(
            ast_schema.body.fixed[4].1.schema,
            tomet_validator_blueprint::MemberSchema::Value(
                tomet_validator_blueprint::ValueSchema::Tuple(_)
            )
        ));
    }

    #[test]
    fn renders_header_attrs_with_two_space_indentation() {
        let spec = CtmtBlueprintSpec::new("demo")
            .header_attr(HeaderAttrSpec::new(
                "single",
                TupleSpec::map().fixed_scope(
                    "nested",
                    ScopeSpec::new()
                        .fixed("a", SeatExpr::int())
                        .fixed("b", SeatExpr::string()),
                ),
            ))
            .header_attr(HeaderAttrSpec::new(
                "multi",
                TupleSpec::map()
                    .fixed_scope(
                        "first",
                        ScopeSpec::new().fixed("x", SeatExpr::bool().optional()),
                    )
                    .fixed("second", SeatExpr::string()),
            ));

        let rendered = render(&spec, &PrinterConfig::default());
        assert_eq!(
            rendered,
            "\
::kind(blueprint)
::blueprint(demo)
::single(nested {
  a: <$int>
  b: <$string>
})
::multi(
  first {
    x: <$bool(optional: true)>
  }
  second: <$string>
)
"
        );
        let parsed = tomet_ast_parser::parse_data_document(&rendered).expect("parses");
        let errs = validate_ctmt_blueprint(&parsed, &Bindings::default());
        assert!(errs.is_empty(), "errors: {errs:?}");
    }

    #[test]
    fn renders_and_roundtrips_recursive_type_defs_and_dynamic_scopes() {
        let zone_pattern_list = SeatExpr::enum_of([
            EnumVariantExpr::ty("string"),
            EnumVariantExpr::list_of(SeatExpr::string()),
        ])
        .optional();

        let source_seat = SeatExpr::enum_of([
            EnumVariantExpr::constructor("catasto", "git"),
            EnumVariantExpr::constructor("catasto", "upstream"),
            EnumVariantExpr::constructor("catasto", "local"),
        ]);

        let spec = CtmtBlueprintSpec::new("catasto")
            .use_vocab("catasto")
            .type_def(
                TypeDefSpec::value(
                    "entry",
                    SeatExpr::enum_of([
                        EnumVariantExpr::constructor("catasto", "repo"),
                        EnumVariantExpr::constructor("catasto", "git"),
                        EnumVariantExpr::constructor("catasto", "upstream"),
                        EnumVariantExpr::constructor("catasto", "local"),
                        EnumVariantExpr::tuple(
                            TupleSpec::new()
                                .positional(source_seat)
                                .fixed("executable", SeatExpr::bool().optional()),
                        ),
                    ]),
                )
                .comment("Single file or repository entry."),
            )
            .type_def(
                TypeDefSpec::scope(
                    "dir",
                    ScopeSpec::new().dynamic(
                        SeatExpr::string().optional(),
                        SeatExpr::enum_of([
                            EnumVariantExpr::named("entry"),
                            EnumVariantExpr::named("dir"),
                        ]),
                    ),
                )
                .comment("Recursive directory scope."),
            )
            .type_def(TypeDefSpec::value(
                "patterns",
                SeatExpr::list_of(SeatExpr::string()),
            ))
            .header_attr(
                HeaderAttrSpec::new(
                    "upstream",
                    TupleSpec::map().dynamic(
                        SeatExpr::string().optional(),
                        SeatExpr::constructor("catasto", "git"),
                    ),
                )
                .comment("Named upstream git repositories."),
            )
            .header_attr(
                HeaderAttrSpec::new(
                    "zone",
                    TupleSpec::map().dynamic(
                        SeatExpr::string().optional(),
                        TupleSpec::map()
                            .fixed("require", zone_pattern_list.clone())
                            .fixed("allow", zone_pattern_list),
                    ),
                )
                .comment("Zone path matching rules."),
            )
            .header_attr(HeaderAttrSpec::new(
                "ignore",
                SeatExpr::named("patterns").optional(),
            ))
            .body(ScopeSpec::new().dynamic(
                SeatExpr::string(),
                SeatExpr::enum_of([
                    EnumVariantExpr::named("entry"),
                    EnumVariantExpr::named("dir"),
                ]),
            ));

        let cfg = PrinterConfig::default();
        let rendered_a = render(&spec, &cfg);
        let rendered_b = render(&spec, &cfg);
        assert_eq!(rendered_a, rendered_b, "rendering must be deterministic");

        assert!(rendered_a.contains("// Single file or repository entry.\n::type(entry: <$enum("));
        assert!(rendered_a.contains(
            "// Recursive directory scope.\n::type(dir {\n  <$string(optional: true)>: <$enum(entry, dir)>\n})"
        ));
        assert!(rendered_a.contains("::type(patterns: <$list(string)>)"));
        assert!(rendered_a.contains("::ignore(<$patterns(optional: true)>)"));
        assert!(rendered_a.contains("<$string>: <$enum(entry, dir)>"));

        // Parse rendered blueprint and verify 1-to-1 schema parity with `to_ast`.
        let parsed_bp =
            tomet_ast_parser::parse_data_document(&rendered_a).expect("generated blueprint parses");
        let ast_bp = to_ast(&spec);

        let schema_rendered =
            extract_ctmt_blueprint_schema(&parsed_bp).expect("extract from rendered");
        let schema_ast = extract_ctmt_blueprint_schema(&ast_bp).expect("extract from to_ast");
        assert_eq!(schema_rendered.target_kind, schema_ast.target_kind);
        assert_eq!(schema_rendered.types.len(), 3);
        assert_eq!(schema_rendered.types.len(), schema_ast.types.len());
        assert!(matches!(
            schema_rendered.types.get("dir"),
            Some(tomet_validator_blueprint::MemberSchema::Scope(_))
        ));
        assert!(matches!(
            schema_ast.types.get("dir"),
            Some(tomet_validator_blueprint::MemberSchema::Scope(_))
        ));
        assert_eq!(
            schema_rendered.header_attrs.len(),
            schema_ast.header_attrs.len()
        );

        // Self-check against catasto vocabulary.
        let vocab = catasto_vocab();
        let bp_bindings = Bindings::for_document(&parsed_bp, [vocab.clone()]);
        let bp_errs = validate_ctmt_blueprint(&parsed_bp, &bp_bindings);
        assert!(bp_errs.is_empty(), "blueprint errors: {bp_errs:?}\n{rendered_a}");

        // Validate nested recursive manifest against both rendered and AST blueprints.
        let valid_manifest = tomet_ast_parser::parse_data_document(
            r#"::kind(catasto)
::use(catasto)
::upstream(
  commonfiles: catasto.git("https://github.com/tomet-lang/commonfiles.git", rev: main)
)
::zone(
  core: (require: "crates/*", allow: ("crates/*", "tests/*"))
)
::ignore(("target/*", "*.tmp"))

".editorconfig": catasto.upstream(commonfiles, path: ".editorconfig")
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
        )
        .expect("valid manifest parses");
        let valid_bindings = Bindings::for_document(&valid_manifest, [vocab.clone()]);
        assert!(
            validate_ctmt_against_blueprint(&valid_manifest, &parsed_bp, &valid_bindings)
                .is_empty()
        );
        assert!(
            validate_ctmt_against_blueprint(&valid_manifest, &ast_bp, &valid_bindings).is_empty()
        );

        let invalid_manifest = tomet_ast_parser::parse_data_document(
            r#"::kind(catasto)
::use(catasto)

bin {
  nested {
    bad: 12345
  }
}
"#,
        )
        .expect("invalid manifest parses");
        let invalid_bindings = Bindings::for_document(&invalid_manifest, [vocab]);
        let errs = validate_ctmt_against_blueprint(&invalid_manifest, &parsed_bp, &invalid_bindings);
        assert_eq!(errs.len(), 1, "expected 1 error, got: {errs:?}");
    }

    #[test]
    fn renders_and_roundtrips_dynamic_scope_blocks() {
        let spec = CtmtBlueprintSpec::new("plugins")
            .type_def(TypeDefSpec::value(
                "item",
                SeatExpr::list_of(SeatExpr::string()),
            ))
            .body(
                ScopeSpec::new().dynamic_scope(
                    SeatExpr::string(),
                    ScopeSpec::new()
                        .fixed("enable", SeatExpr::bool())
                        .fixed("tags", SeatExpr::named("item").optional()),
                ),
            );

        let rendered = render(&spec, &PrinterConfig::default());
        assert_eq!(
            rendered,
            "\
::kind(blueprint)
::blueprint(plugins)
::type(item: <$list(string)>)

<$string> {
  enable: <$bool>
  tags: <$item(optional: true)>
}
"
        );

        let parsed = tomet_ast_parser::parse_data_document(&rendered).expect("parses");
        let ast = to_ast(&spec);

        assert!(validate_ctmt_blueprint(&parsed, &Bindings::default()).is_empty());
        assert!(validate_ctmt_blueprint(&ast, &Bindings::default()).is_empty());

        let schema_rendered = extract_ctmt_blueprint_schema(&parsed).expect("extracts");
        let schema_ast = extract_ctmt_blueprint_schema(&ast).expect("ast extracts");
        assert!(matches!(
            schema_rendered.body.dynamic,
            Some((_, tomet_validator_blueprint::MemberSchema::Scope(_)))
        ));
        assert!(matches!(
            schema_ast.body.dynamic,
            Some((_, tomet_validator_blueprint::MemberSchema::Scope(_)))
        ));

        let valid = tomet_ast_parser::parse_data_document(
            r#"::kind(plugins)

search {
  enable: true
  tags: ("fulltext", "index")
}
"#,
        )
        .expect("valid parses");
        assert!(
            validate_ctmt_against_blueprint(&valid, &parsed, &Bindings::default()).is_empty()
        );
        assert!(validate_ctmt_against_blueprint(&valid, &ast, &Bindings::default()).is_empty());
    }
}
