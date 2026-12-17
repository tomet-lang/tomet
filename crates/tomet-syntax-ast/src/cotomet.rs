//! Pure cotomet data model: [`Document`], [`Value`], [`Tuple`], [`Scope`], [`Bindings`], and [`Member`].
//!
//! Unlike [`crate::Value`], which also holds the constructs that stand for a value not yet known
//! (`Expr`, `Hole`, `TypeSlot`) and [`EntryKey::TypeSlot`](crate::EntryKey::TypeSlot), a cotomet
//! [`Value`] is only what is written down: [`Value::Scalar`], [`Value::Tuple`],
//! [`Value::Constructor`], [`Value::Element`], and [`Value::Blocks`] -- content, `key: [...]` or
//! `key: | prose`, the Tomet a data file holds as a value. Keys in cotomet containers are plain
//! [`String`]s.
//!
//! =[ Wire ]
//!
//! Every type derives `Serialize` and `Deserialize` (and `JsonSchema` under the
//! `schema` feature) for lossless AST-wire round-tripping, and projects to
//! [`PlainValue`] via `to_plain`.

use crate::plain::{PlainProject, not_plain, scalar_to_plain, tuple_to_plain_with};
use crate::{Block, Element, EntryKey, NotPlain, NotPlainReason, PlainValue};
use serde::{Deserialize, Serialize};
use std::fmt;
use tomet_scalar::Scalar;
use tomet_span::Span;

/// A closed cotomet tuple: positional [`Value`]s followed by [`String`]-keyed [`Bindings`].
pub type Tuple = crate::Tuple<Value, String>;

/// An open cotomet scope: [`String`]-keyed [`Bindings`] and all opening source spans.
pub type Scope = crate::Scope<Value, String>;

/// Ordered distinct `(String, Member)` bindings for cotomet.
pub type Bindings = crate::Bindings<Value, String>;

/// A keyed member in cotomet: either a closed [`Value`] or an open [`Scope`].
pub type Member = crate::Member<Value, String>;

/// A parsed standalone cotomet data document (`.ctmt`): preamble `::attribute`s plus root [`Scope`].
pub type Document = crate::Document<Scope>;

/// A pure cotomet data value.
///
/// Only what is written down can be constructed: scalars, tuples, inert constructors, embedded
/// `@name(...)` elements, and content. What stands for a value not yet known (`Expr`, `Hole`,
/// `TypeSlot`) is excluded at the type level. An element and content are Tomet, kept as the
/// Tomet AST they were read as.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "schema", schemars(rename = "CotometValue"))]
pub enum Value {
    /// A scalar value: `none`, `auto`, a boolean, an integer, a float,
    /// a number kept as written, or text. See [`tomet_scalar::Scalar`].
    Scalar(Scalar),
    /// `(a, b, k: v)` -- a closed container of positional items followed by keyed bindings.
    /// `()` is the empty tuple and `(x)` is a tuple with one unnamed item. See [`Tuple`].
    Tuple(Tuple),
    /// `name(a, b, ...)` -- an uninterpreted constructor (`enum(...)`, `rgb(...)`, etc.).
    Constructor(String, Tuple),
    /// An `@`-sigiled element embedded as data (`@icon(flame)`). See [`Element`].
    Element(Box<Element>),
    /// Content: Tomet prose held as a value, written `key: [ ... ]` or as a `|` run
    /// (`key: | prose`, continued by `|` lines in the same column). The same tree either way.
    Blocks(Vec<Block>),
}

impl Value {
    /// Returns the scalar if this value is [`Value::Scalar`].
    pub fn as_scalar(&self) -> Option<&Scalar> {
        match self {
            Value::Scalar(s) => Some(s),
            _ => None,
        }
    }

    /// Returns the tuple if this value is [`Value::Tuple`].
    pub fn as_tuple(&self) -> Option<&Tuple> {
        match self {
            Value::Tuple(t) => Some(t),
            _ => None,
        }
    }

    /// Mutably borrows the tuple if this value is [`Value::Tuple`].
    pub fn as_tuple_mut(&mut self) -> Option<&mut Tuple> {
        match self {
            Value::Tuple(t) => Some(t),
            _ => None,
        }
    }

    /// Returns `(name, args)` if this value is [`Value::Constructor`].
    pub fn as_constructor(&self) -> Option<(&str, &Tuple)> {
        match self {
            Value::Constructor(name, args) => Some((name.as_str(), args)),
            _ => None,
        }
    }

    /// Returns the element if this value is [`Value::Element`].
    pub fn as_element(&self) -> Option<&Element> {
        match self {
            Value::Element(el) => Some(el),
            _ => None,
        }
    }

    /// Returns the content if this value is [`Value::Blocks`].
    pub fn as_blocks(&self) -> Option<&[Block]> {
        match self {
            Value::Blocks(blocks) => Some(blocks),
            _ => None,
        }
    }

    /// Returns the text slice if this value is [`Value::Scalar(Scalar::Text(..))`].
    pub fn as_str(&self) -> Option<&str> {
        match self {
            Value::Scalar(Scalar::Text(s)) => Some(s.as_str()),
            _ => None,
        }
    }

    /// Returns the boolean if this value is [`Value::Scalar(Scalar::Bool(..))`].
    pub fn as_bool(&self) -> Option<bool> {
        match self {
            Value::Scalar(Scalar::Bool(b)) => Some(*b),
            _ => None,
        }
    }

    /// Returns the 64-bit integer if this value is [`Value::Scalar(Scalar::Int(..))`].
    pub fn as_i64(&self) -> Option<i64> {
        match self {
            Value::Scalar(Scalar::Int(i)) => Some(*i),
            _ => None,
        }
    }

    /// Returns a finite `f64` if this value is an integer, float, or numeric scalar.
    pub fn as_f64(&self) -> Option<f64> {
        match self {
            Value::Scalar(Scalar::Int(i)) => Some(*i as f64),
            Value::Scalar(s) => s.as_number(),
            _ => None,
        }
    }

    /// Whether this value is `none` (`Value::Scalar(Scalar::None)`).
    pub fn is_none(&self) -> bool {
        matches!(self, Value::Scalar(Scalar::None))
    }

    /// Looks up `key` if this value is a [`Value::Tuple`].
    pub fn get(&self, key: &str) -> Option<&Value> {
        self.as_tuple().and_then(|t| t.get(key))
    }

    /// Projects this value to plain JSON data, or returns [`NotPlain`] on the first non-plain node.
    pub fn to_plain(&self) -> Result<PlainValue, NotPlain> {
        value_to_plain(self, &mut Vec::new())
    }
}

impl PlainProject for Value {
    fn project_plain(&self, path: &mut Vec<String>) -> Result<PlainValue, NotPlain> {
        value_to_plain(self, path)
    }
}

fn value_to_plain(v: &Value, path: &mut Vec<String>) -> Result<PlainValue, NotPlain> {
    match v {
        Value::Scalar(scalar) => scalar_to_plain(scalar, path),
        Value::Tuple(t) => tuple_to_plain_with(t, path, &mut value_to_plain),
        Value::Constructor(..) => Err(not_plain(NotPlainReason::Constructor, path)),
        Value::Element(_) => Err(not_plain(NotPlainReason::Element, path)),
        Value::Blocks(_) => Err(not_plain(NotPlainReason::Blocks, path)),
    }
}

impl From<Scalar> for Value {
    fn from(s: Scalar) -> Self {
        Value::Scalar(s)
    }
}

impl From<Tuple> for Value {
    fn from(t: Tuple) -> Self {
        Value::Tuple(t)
    }
}

impl From<Element> for Value {
    fn from(el: Element) -> Self {
        Value::Element(Box::new(el))
    }
}

impl From<Box<Element>> for Value {
    fn from(el: Box<Element>) -> Self {
        Value::Element(el)
    }
}

impl From<Vec<Block>> for Value {
    fn from(blocks: Vec<Block>) -> Self {
        Value::Blocks(blocks)
    }
}

impl From<&str> for Value {
    fn from(s: &str) -> Self {
        Value::Scalar(Scalar::Text(s.to_string()))
    }
}

impl From<String> for Value {
    fn from(s: String) -> Self {
        Value::Scalar(Scalar::Text(s))
    }
}

impl From<bool> for Value {
    fn from(b: bool) -> Self {
        Value::Scalar(Scalar::Bool(b))
    }
}

impl From<i64> for Value {
    fn from(i: i64) -> Self {
        Value::Scalar(Scalar::Int(i))
    }
}

impl From<f64> for Value {
    fn from(f: f64) -> Self {
        Value::Scalar(Scalar::Float(f))
    }
}

impl From<Member> for crate::Member {
    fn from(member: Member) -> Self {
        match member {
            crate::Member::Value(v) => crate::Member::Value(crate::Value::from(v)),
            crate::Member::Scope(s) => crate::Member::Scope(crate::Scope::from(s)),
        }
    }
}

impl From<Bindings> for crate::Bindings {
    fn from(bindings: Bindings) -> Self {
        crate::Bindings::from_entries(
            bindings
                .into_entries()
                .map(|(k, m)| (EntryKey::Name(k), crate::Member::from(m))),
        )
    }
}

impl From<Scope> for crate::Scope {
    fn from(scope: Scope) -> Self {
        let spans = scope.spans().to_vec();
        crate::Scope::from_bindings(crate::Bindings::from(scope.into_bindings())).with_spans(spans)
    }
}

impl From<Tuple> for crate::Tuple {
    fn from(tuple: Tuple) -> Self {
        let span = tuple.span();
        let (items, bindings) = tuple.into_parts();
        let out = crate::Tuple::try_from_parts(
            items.into_iter().map(crate::Value::from),
            crate::Bindings::from(bindings),
        )
        .expect("cotomet::Tuple already enforces distinct keys");
        match span {
            Some(s) => out.with_span(s),
            None => out,
        }
    }
}

impl From<Value> for crate::Value {
    fn from(value: Value) -> Self {
        match value {
            Value::Scalar(s) => crate::Value::Scalar(s),
            Value::Tuple(t) => crate::Value::Tuple(crate::Tuple::from(t)),
            Value::Constructor(name, args) => {
                crate::Value::Constructor(name, crate::Tuple::from(args))
            }
            Value::Element(el) => crate::Value::Element(el),
            Value::Blocks(blocks) => crate::Value::Blocks(blocks),
        }
    }
}

/// Error returned when converting a [`crate::Value`], [`crate::Tuple`], [`crate::Scope`],
/// [`crate::Bindings`], or [`crate::Member`] into pure cotomet data fails because it contains a
/// construct that stands for a value not yet known.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NotData {
    /// What non-data construct was encountered.
    pub reason: NotDataReason,
    /// Key path from the root to the offending node. Empty at the root.
    pub path: Vec<String>,
    /// Source span of the offending construct, if known.
    pub span: Option<Span>,
}

/// Why a Tomet AST node is not pure cotomet data.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NotDataReason {
    /// An unquoted `{$ ... }`, `$(...)`, or `$name(...)` expression.
    Expr,
    /// A `<?matcher(...)>` hole.
    Hole,
    /// A `<$type(...)>` type slot in value position.
    TypeSlot,
    /// A `<$type(...)>` type slot in binding key position.
    TypeSlotKey,
}

impl NotDataReason {
    /// Human-readable description matching cotomet parser diagnostics.
    pub fn describe(self) -> &'static str {
        match self {
            NotDataReason::Expr => {
                "an expression (`{$ ... }`, `$(...)`, `$name(...)`) is not read: this reader reads data only"
            }
            NotDataReason::Hole => "a hole (`<?...>`) is not read: this reader reads data only",
            NotDataReason::TypeSlot | NotDataReason::TypeSlotKey => {
                "a type slot (`<$type>`) is not read: this reader reads data only"
            }
        }
    }
}

impl fmt::Display for NotData {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.reason.describe())?;
        if !self.path.is_empty() {
            write!(f, " (at `{}`)", self.path.join("."))?;
        }
        Ok(())
    }
}

impl std::error::Error for NotData {}

fn convert_value(v: crate::Value, path: &mut Vec<String>) -> Result<Value, NotData> {
    match v {
        crate::Value::Scalar(s) => Ok(Value::Scalar(s)),
        crate::Value::Tuple(t) => convert_tuple(t, path).map(Value::Tuple),
        crate::Value::Constructor(name, args) => {
            convert_tuple(args, path).map(|t| Value::Constructor(name, t))
        }
        crate::Value::Element(el) => Ok(Value::Element(el)),
        crate::Value::Blocks(blocks) => Ok(Value::Blocks(blocks)),
        crate::Value::Expr(expr) => Err(NotData {
            reason: NotDataReason::Expr,
            path: path.clone(),
            span: Some(expr.span),
        }),
        crate::Value::Hole(hole) => Err(NotData {
            reason: NotDataReason::Hole,
            path: path.clone(),
            span: Some(hole.span),
        }),
        crate::Value::TypeSlot(slot) => Err(NotData {
            reason: NotDataReason::TypeSlot,
            path: path.clone(),
            span: Some(slot.span),
        }),
    }
}

fn convert_member(m: crate::Member, path: &mut Vec<String>) -> Result<Member, NotData> {
    match m {
        crate::Member::Value(v) => convert_value(v, path).map(crate::Member::Value),
        crate::Member::Scope(s) => convert_scope(s, path).map(crate::Member::Scope),
    }
}

fn convert_bindings(b: crate::Bindings, path: &mut Vec<String>) -> Result<Bindings, NotData> {
    let mut entries = Vec::with_capacity(b.len());
    for (key, member) in b.into_entries() {
        let name = match key {
            EntryKey::Name(name) => name,
            EntryKey::TypeSlot(slot) => {
                return Err(NotData {
                    reason: NotDataReason::TypeSlotKey,
                    path: path.clone(),
                    span: Some(slot.span),
                });
            }
        };
        path.push(name.clone());
        let converted = convert_member(member, path)?;
        path.pop();
        entries.push((name, converted));
    }
    Ok(Bindings::try_from_entries(entries)
        .expect("crate::Bindings already enforces distinct keys"))
}

fn convert_scope(s: crate::Scope, path: &mut Vec<String>) -> Result<Scope, NotData> {
    let spans = s.spans().to_vec();
    let bindings = convert_bindings(s.into_bindings(), path)?;
    Ok(Scope::from_bindings(bindings).with_spans(spans))
}

fn convert_tuple(t: crate::Tuple, path: &mut Vec<String>) -> Result<Tuple, NotData> {
    let span = t.span();
    let (items, bindings) = t.into_parts();
    let mut pure_items = Vec::with_capacity(items.len());
    for (pos, v) in items.into_iter().enumerate() {
        path.push(pos.to_string());
        let converted = convert_value(v, path)?;
        path.pop();
        pure_items.push(converted);
    }
    let pure_bindings = convert_bindings(bindings, path)?;
    let out = Tuple::try_from_parts(pure_items, pure_bindings)
        .expect("crate::Tuple already enforces distinct non-type-slot keys");
    Ok(match span {
        Some(s) => out.with_span(s),
        None => out,
    })
}

impl TryFrom<crate::Value> for Value {
    type Error = NotData;

    fn try_from(value: crate::Value) -> Result<Self, Self::Error> {
        convert_value(value, &mut Vec::new())
    }
}

impl TryFrom<crate::Tuple> for Tuple {
    type Error = NotData;

    fn try_from(tuple: crate::Tuple) -> Result<Self, Self::Error> {
        convert_tuple(tuple, &mut Vec::new())
    }
}

impl TryFrom<crate::Scope> for Scope {
    type Error = NotData;

    fn try_from(scope: crate::Scope) -> Result<Self, Self::Error> {
        convert_scope(scope, &mut Vec::new())
    }
}

impl TryFrom<crate::Bindings> for Bindings {
    type Error = NotData;

    fn try_from(bindings: crate::Bindings) -> Result<Self, Self::Error> {
        convert_bindings(bindings, &mut Vec::new())
    }
}

impl TryFrom<crate::Member> for Member {
    type Error = NotData;

    fn try_from(member: crate::Member) -> Result<Self, Self::Error> {
        convert_member(member, &mut Vec::new())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Block, Data, Expr, ExprKind, Expression, Hole, Name, Placement, TypeSlot};

    fn int(n: i64) -> Value {
        Value::Scalar(Scalar::Int(n))
    }

    fn text(s: &str) -> Value {
        Value::Scalar(Scalar::Text(s.into()))
    }

    #[test]
    fn ergonomic_value_and_tuple_accessors_work() {
        let t = Tuple::try_from_parts(
            [text("first")],
            [
                ("flag".into(), Member::Value(Value::from(true))),
                ("count".into(), Member::Value(Value::from(7_i64))),
                ("ratio".into(), Member::Value(Value::from(2.5_f64))),
                ("empty".into(), Member::Value(Value::Scalar(Scalar::None))),
                (
                    "ctor".into(),
                    Member::Value(Value::Constructor(
                        "rgb".into(),
                        Tuple::from_unnamed([int(1), int(2), int(3)]),
                    )),
                ),
            ],
        )
        .unwrap();
        assert_eq!(t.len(), 6);
        assert!(!t.is_empty());
        assert_eq!(t.get("0").and_then(Value::as_str), Some("first"));
        assert_eq!(t.nth_unnamed(0).and_then(Value::as_str), Some("first"));
        assert_eq!(t.get("flag").and_then(Value::as_bool), Some(true));
        assert_eq!(t.get("count").and_then(Value::as_i64), Some(7));
        assert_eq!(t.get("count").and_then(Value::as_f64), Some(7.0));
        assert_eq!(t.get("ratio").and_then(Value::as_f64), Some(2.5));
        assert!(t.get("empty").is_some_and(Value::is_none));
        let (name, args) = t.get("ctor").and_then(Value::as_constructor).unwrap();
        assert_eq!(name, "rgb");
        assert_eq!(args.len(), 3);

        let wrapped = Value::Tuple(t);
        assert_eq!(wrapped.get("flag").and_then(Value::as_bool), Some(true));
        assert_eq!(wrapped.as_tuple().unwrap().bindings().len(), 5);
        assert_eq!(wrapped.as_tuple().unwrap().items().len(), 1);
    }

    #[test]
    fn tuple_key_rules_and_wire_round_trip() {
        let unnamed = Tuple::from_unnamed([int(1), int(2)]);
        let canonical = Tuple::from_named([("0".into(), int(1)), ("1".into(), int(2))]);
        assert_eq!(unnamed, canonical);
        assert!(canonical.has_no_bindings());

        let mut dup_t = Tuple::from_unnamed([int(1)]);
        let dup = dup_t.try_push_named("0", int(2)).unwrap_err();
        assert_eq!((dup.key.as_str(), dup.index), ("0", 1));

        let mixed = Value::Tuple(
            Tuple::try_from_parts([int(10)], [("k".into(), Member::Value(text("v")))])
                .unwrap()
                .with_span(Span::new(1, 9)),
        );
        let json = serde_json::to_string(&mixed).unwrap();
        let back: Value = serde_json::from_str(&json).unwrap();
        assert_eq!(back, mixed);
        assert!(
            back.as_tuple()
                .unwrap()
                .span()
                .unwrap()
                .exact_eq(&Span::new(1, 9))
        );
    }

    #[test]
    fn converts_to_and_from_tomet_ast_value_and_scope() {
        let el = Element {
            name: Name::bare("icon"),
            placement: Placement::Inline,
            data: Data {
                args: Some(crate::Tuple::from_unnamed([crate::Value::Scalar(
                    Scalar::Text("flame".into()),
                )])),
                meta: None,
            },
            content: None,
            id: None,
            connects: vec![],
            span: Span::new(2, 14),
        };
        let nested_scope = Scope::from_named([("x".into(), int(9))]).with_span(Span::new(0, 5));
        let pure_scope = Scope::from_entries([
            ("s".into(), Member::Value(int(42))),
            (
                "c".into(),
                Member::Value(Value::Constructor(
                    "enum".into(),
                    Tuple::from_unnamed([text("a")]),
                )),
            ),
            ("e".into(), Member::Value(Value::Element(Box::new(el)))),
            (
                "note".into(),
                Member::Value(Value::Blocks(vec![Block::Paragraph(
                    crate::Paragraph::new(
                        vec![crate::Inline::Text("prose".into())],
                        Span::new(20, 25),
                    ),
                )])),
            ),
            ("sub".into(), Member::Scope(nested_scope)),
        ]);

        let ast: crate::Scope = pure_scope.clone().into();
        let back = Scope::try_from(ast).unwrap();
        assert_eq!(back, pure_scope);
        assert!(
            back.get_scope("sub").unwrap().spans()[0].exact_eq(&Span::new(0, 5))
        );
    }

    #[test]
    fn try_from_rejects_all_non_data_variants() {
        let expr = Expr {
            kind: ExprKind::Identifier("x".into()),
            span: Span::new(1, 2),
        };
        let slot = TypeSlot {
            expr: expr.clone(),
            span: Span::new(3, 7),
        };
        let hole = Hole {
            matcher: None,
            placement: Placement::Inline,
            data: Data::default(),
            content: None,
            span: Span::new(8, 11),
        };
        let cases = [
            (
                crate::Value::Expr(Expression {
                    expr,
                    span: Span::new(0, 4),
                }),
                NotDataReason::Expr,
                Some(Span::new(0, 4)),
            ),
            (
                crate::Value::Hole(Box::new(hole)),
                NotDataReason::Hole,
                Some(Span::new(8, 11)),
            ),
            (
                crate::Value::TypeSlot(slot.clone()),
                NotDataReason::TypeSlot,
                Some(Span::new(3, 7)),
            ),
            (
                crate::Value::Tuple(
                    crate::Tuple::try_from_bindings([(
                        EntryKey::TypeSlot(slot),
                        crate::Member::Value(crate::Value::Scalar(Scalar::Int(1))),
                    )])
                    .unwrap(),
                ),
                NotDataReason::TypeSlotKey,
                Some(Span::new(3, 7)),
            ),
        ];

        for (ast, reason, span) in cases {
            let err = Value::try_from(ast).unwrap_err();
            assert_eq!(err.reason, reason);
            match (err.span, span) {
                (Some(a), Some(b)) => assert!(a.exact_eq(&b)),
                (None, None) => {}
                other => panic!("unexpected span: {other:?}"),
            }
        }
    }

    #[test]
    fn plain_projection_works_on_cotomet_values_and_scopes() {
        let s = Scope::from_entries([
            ("title".into(), Member::Value(text("T"))),
            (
                "tags".into(),
                Member::Value(Value::Tuple(Tuple::from_unnamed([text("a"), text("b")]))),
            ),
            (
                "meta".into(),
                Member::Scope(Scope::from_named([("draft".into(), Value::from(true))])),
            ),
        ]);
        let plain = s.to_plain().unwrap();
        assert_eq!(
            serde_json::to_string(&plain).unwrap(),
            r#"{"title":"T","tags":["a","b"],"meta":{"draft":true}}"#
        );
    }
}
