//! The plain-data projection of a [`Value`], [`Tuple`], [`Scope`], [`Bindings`], or [`Member`]:
//! [`PlainValue`], and what refuses to become one, [`NotPlain`].
//!
//! A [`Value`] has two serde forms, for two readers. Its derived form (see [`Value`]) is the AST
//! wire: lossless, tagged, and read back as the same value. [`PlainValue`] is the other one, for a
//! reader who wants *data* -- `null`, booleans, numbers, strings, arrays and objects, what every
//! language already has -- and does not want to learn the AST to get it: a document's `::meta`, a
//! `.ctmt` document or value, the value a script parses out of a string.

use crate::{BindingKey, Bindings, Member, Scope, Tuple, Value};
use serde::{Serialize, ser};
use std::fmt;
use tomet_scalar::Scalar;

/// Plain data: what a [`Value`] or [`Scope`] says when it is only data, as the JSON every language
/// has. It is what `parseValue`, `loads`, and the `meta` of a processed file hand out.
///
/// =[ Rules ]
///
/// The projection is explicitly lossy, and it does not round-trip: a [`PlainValue`] is not a
/// [`Value`], and nothing reads one back into one (it is written, never read).
///
/// - `none` is `null`, a boolean is a boolean, an integer is an integer and a text is a string.
/// - A float, and a number kept as written, is a float: `1.10` is `1.1`, `1e3` is `1000.0` and an
///   integer beyond an `i64` is the nearest `f64`. One with no finite `f64` (`1e999`, `NaN`) has no
///   plain form and is an error: a string that stood for it would be indistinguishable from a text.
/// - A [`Tuple`] with at least one positional item and no keyed bindings is an array. Any other
///   tuple is an object in written order: positional items first (`"0"`, `"1"`, ...), then keyed
///   bindings. An empty tuple is an empty object.
/// - A [`Scope`] or [`Bindings`] is always an object in written order.
/// - Everything else has no plain form and is refused ([`NotPlain`]), never lowered to a stand-in.
///   `auto`, [`Value::Constructor`], [`Value::Expr`], [`Value::Hole`], [`Value::TypeSlot`],
///   [`Value::Element`], [`Value::Blocks`], and type-slot keys are refused.
///
/// An object keeps its entries in order and holds no key twice. Serialized, it is the natural JSON
/// of its shape (`null`, a boolean, a number, a string, an array, an object) with no tag of its own.
#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "schema", schemars(untagged))]
pub enum PlainValue {
    /// `none`.
    Null,
    /// A boolean.
    Bool(bool),
    /// An integer.
    Int(i64),
    /// A float, or a number kept as written.
    Float(f64),
    /// A text.
    Text(String),
    /// A tuple with positional items and no keyed bindings.
    Array(Vec<PlainValue>),
    /// A scope, bindings, or any tuple with bindings (or an empty tuple), in written order.
    Object(
        #[cfg_attr(
            feature = "schema",
            schemars(with = "std::collections::BTreeMap<String, PlainValue>")
        )]
        Vec<(String, PlainValue)>,
    ),
}

/// What a [`Value`] or [`Scope`] holds that is not plain data, and where.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NotPlain {
    /// What it is that has no plain form.
    pub reason: NotPlainReason,
    /// The keys from the root to the container or value at fault: a name, or a position in decimal.
    /// Empty at the root.
    pub path: Vec<String>,
}

/// Why a [`Value`] or [`Bindings`] has no plain form.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NotPlainReason {
    /// `auto`: leaves the value to the system, which says nothing as data.
    Auto,
    /// A float, or a number kept as written, that no finite `f64` holds.
    NotFinite,
    /// A [`Value::Constructor`].
    Constructor,
    /// A [`Value::Expr`].
    Expr,
    /// A [`Value::Hole`].
    Hole,
    /// A [`Value::TypeSlot`].
    TypeSlot,
    /// A binding keyed by a type slot. It is `path` that names the enclosing container.
    TypeSlotKey,
    /// A [`Value::Element`].
    Element,
    /// A [`Value::Blocks`].
    Blocks,
}

impl NotPlainReason {
    fn describe(self) -> &'static str {
        match self {
            NotPlainReason::Auto => "`auto`",
            NotPlainReason::NotFinite => "a number with no finite value",
            NotPlainReason::Constructor => "a constructor",
            NotPlainReason::Expr => "an expression",
            NotPlainReason::Hole => "a hole",
            NotPlainReason::TypeSlot => "a type slot",
            NotPlainReason::TypeSlotKey => "a type slot key",
            NotPlainReason::Element => "an element",
            NotPlainReason::Blocks => "block content",
        }
    }
}

impl fmt::Display for NotPlain {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} is not plain data", self.reason.describe())?;
        if !self.path.is_empty() {
            write!(f, " (at `{}`)", self.path.join("."))?;
        }
        Ok(())
    }
}

impl std::error::Error for NotPlain {}

impl Value {
    /// This value as plain data, or the first node in it that has none. See the [module](self).
    pub fn to_plain(&self) -> Result<PlainValue, NotPlain> {
        value_to_plain(self, &mut Vec::new())
    }
}

/// Internal projection hook implemented by [`Value`] and [`crate::cotomet::Value`].
#[doc(hidden)]
pub trait PlainProject {
    fn project_plain(&self, path: &mut Vec<String>) -> Result<PlainValue, NotPlain>;
}

impl PlainProject for Value {
    fn project_plain(&self, path: &mut Vec<String>) -> Result<PlainValue, NotPlain> {
        value_to_plain(self, path)
    }
}

impl<V: PlainProject, K: BindingKey> Tuple<V, K> {
    /// This tuple as plain data: an array or an object, or the first node in it that has no plain
    /// form. See the [module](self).
    pub fn to_plain(&self) -> Result<PlainValue, NotPlain> {
        tuple_to_plain_with(self, &mut Vec::new(), &mut V::project_plain)
    }

    /// The entries of this tuple that are plain data, each as its key and its plain value, in
    /// written order; the rest are left out.
    pub fn plain_entries(&self) -> impl Iterator<Item = (String, PlainValue)> + '_ {
        let items = self.items().iter().enumerate().filter_map(|(pos, v)| {
            Some((pos.to_string(), v.project_plain(&mut Vec::new()).ok()?))
        });
        let bindings = self.bindings().plain_entries();
        items.chain(bindings)
    }
}

impl<V: PlainProject, K: BindingKey> Bindings<V, K> {
    /// These bindings as a plain JSON object, or the first node in them that has no plain form.
    pub fn to_plain(&self) -> Result<PlainValue, NotPlain> {
        bindings_to_plain_with(self, &mut Vec::new(), &mut V::project_plain)
    }

    /// The entries of these bindings that are plain data, each as its key name and plain value,
    /// in written order; entries with type-slot keys or non-plain values are left out.
    pub fn plain_entries(&self) -> impl Iterator<Item = (String, PlainValue)> + '_ {
        self.entries().filter_map(|(key, member)| {
            let name = key.as_name()?.to_string();
            Some((name, member.to_plain().ok()?))
        })
    }
}

impl<V: PlainProject, K: BindingKey> Scope<V, K> {
    /// This scope as a plain JSON object, or the first node in it that has no plain form.
    pub fn to_plain(&self) -> Result<PlainValue, NotPlain> {
        self.bindings().to_plain()
    }

    /// The entries of this scope that are plain data, in written order.
    pub fn plain_entries(&self) -> impl Iterator<Item = (String, PlainValue)> + '_ {
        self.bindings().plain_entries()
    }
}

impl<V: PlainProject, K: BindingKey> Member<V, K> {
    /// This member as plain data, or the first node in it that has no plain form.
    pub fn to_plain(&self) -> Result<PlainValue, NotPlain> {
        member_to_plain_with(self, &mut Vec::new(), &mut V::project_plain)
    }
}

impl TryFrom<&Value> for PlainValue {
    type Error = NotPlain;

    fn try_from(v: &Value) -> Result<Self, NotPlain> {
        v.to_plain()
    }
}

impl TryFrom<&Scope> for PlainValue {
    type Error = NotPlain;

    fn try_from(s: &Scope) -> Result<Self, NotPlain> {
        s.to_plain()
    }
}

pub(crate) fn not_plain(reason: NotPlainReason, path: &[String]) -> NotPlain {
    NotPlain {
        reason,
        path: path.to_vec(),
    }
}

pub(crate) fn scalar_to_plain(scalar: &Scalar, path: &[String]) -> Result<PlainValue, NotPlain> {
    Ok(match scalar {
        Scalar::None => PlainValue::Null,
        Scalar::Auto => return Err(not_plain(NotPlainReason::Auto, path)),
        Scalar::Bool(b) => PlainValue::Bool(*b),
        Scalar::Int(i) => PlainValue::Int(*i),
        Scalar::Float(_) | Scalar::Number(_) => match scalar.as_number() {
            Some(f) if f.is_finite() => PlainValue::Float(f),
            _ => return Err(not_plain(NotPlainReason::NotFinite, path)),
        },
        Scalar::Text(text) => PlainValue::Text(text.clone()),
    })
}

pub(crate) fn member_to_plain_with<V, K: BindingKey>(
    member: &Member<V, K>,
    path: &mut Vec<String>,
    value_fn: &mut impl FnMut(&V, &mut Vec<String>) -> Result<PlainValue, NotPlain>,
) -> Result<PlainValue, NotPlain> {
    match member {
        Member::Value(v) => value_fn(v, path),
        Member::Scope(s) => bindings_to_plain_with(s.bindings(), path, value_fn),
    }
}

pub(crate) fn bindings_to_plain_with<V, K: BindingKey>(
    bindings: &Bindings<V, K>,
    path: &mut Vec<String>,
    value_fn: &mut impl FnMut(&V, &mut Vec<String>) -> Result<PlainValue, NotPlain>,
) -> Result<PlainValue, NotPlain> {
    let mut object = Vec::with_capacity(bindings.len());
    for (key, member) in bindings {
        let Some(name) = key.as_name() else {
            return Err(not_plain(NotPlainReason::TypeSlotKey, path));
        };
        let key_str = name.to_string();
        path.push(key_str.clone());
        let plain = member_to_plain_with(member, path, value_fn);
        path.pop();
        object.push((key_str, plain?));
    }
    Ok(PlainValue::Object(object))
}

pub(crate) fn tuple_to_plain_with<V, K: BindingKey>(
    t: &Tuple<V, K>,
    path: &mut Vec<String>,
    value_fn: &mut impl FnMut(&V, &mut Vec<String>) -> Result<PlainValue, NotPlain>,
) -> Result<PlainValue, NotPlain> {
    if !t.is_empty() && t.has_no_bindings() {
        return t
            .items()
            .iter()
            .enumerate()
            .map(|(position, v)| {
                path.push(position.to_string());
                let plain = value_fn(v, path);
                path.pop();
                plain
            })
            .collect::<Result<_, _>>()
            .map(PlainValue::Array);
    }
    let mut object = Vec::with_capacity(t.len());
    for (position, v) in t.items().iter().enumerate() {
        let key = position.to_string();
        path.push(key.clone());
        let plain = value_fn(v, path);
        path.pop();
        object.push((key, plain?));
    }
    for (key, member) in t.bindings() {
        let Some(name) = key.as_name() else {
            return Err(not_plain(NotPlainReason::TypeSlotKey, path));
        };
        let key_str = name.to_string();
        path.push(key_str.clone());
        let plain = member_to_plain_with(member, path, value_fn);
        path.pop();
        object.push((key_str, plain?));
    }
    Ok(PlainValue::Object(object))
}

fn value_to_plain(v: &Value, path: &mut Vec<String>) -> Result<PlainValue, NotPlain> {
    Ok(match v {
        Value::Scalar(scalar) => scalar_to_plain(scalar, path)?,
        Value::Tuple(t) => tuple_to_plain_with(t, path, &mut value_to_plain)?,
        Value::Constructor(..) => return Err(not_plain(NotPlainReason::Constructor, path)),
        Value::Expr(_) => return Err(not_plain(NotPlainReason::Expr, path)),
        Value::Hole(_) => return Err(not_plain(NotPlainReason::Hole, path)),
        Value::TypeSlot(_) => return Err(not_plain(NotPlainReason::TypeSlot, path)),
        Value::Element(_) => return Err(not_plain(NotPlainReason::Element, path)),
        Value::Blocks(_) => return Err(not_plain(NotPlainReason::Blocks, path)),
    })
}

impl Serialize for PlainValue {
    fn serialize<S: ser::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self {
            PlainValue::Null => serializer.serialize_none(),
            PlainValue::Bool(b) => serializer.serialize_bool(*b),
            PlainValue::Int(i) => serializer.serialize_i64(*i),
            PlainValue::Float(f) => serializer.serialize_f64(*f),
            PlainValue::Text(text) => serializer.serialize_str(text),
            PlainValue::Array(items) => serializer.collect_seq(items),
            PlainValue::Object(entries) => {
                serializer.collect_map(entries.iter().map(|(k, v)| (k, v)))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Block, Element, EntryKey, Expr, ExprKind, Expression, Hole, Name, TypeSlot};
    use tomet_span::Span;

    fn scalar(s: Scalar) -> Value {
        Value::Scalar(s)
    }

    fn int(n: i64) -> Value {
        scalar(Scalar::Int(n))
    }

    fn expr() -> Expr {
        Expr {
            kind: ExprKind::Identifier("x".into()),
            span: Span::dummy(),
        }
    }

    fn json(plain: &PlainValue) -> String {
        serde_json::to_string(plain).unwrap()
    }

    fn plain_json(v: &Value) -> String {
        json(&v.to_plain().unwrap())
    }

    fn mixed() -> Tuple {
        Tuple::try_from_parts(
            [int(10), int(30)],
            [(EntryKey::Name("foo".into()), Member::Value(int(20)))],
        )
        .unwrap()
    }

    #[test]
    fn a_scalar_is_the_data_it_says() {
        let cases = [
            (Scalar::None, "null"),
            (Scalar::Bool(true), "true"),
            (Scalar::Int(-3), "-3"),
            (Scalar::Float(0.5), "0.5"),
            (Scalar::Text("auto".into()), r#""auto""#),
            (Scalar::Text("1.10".into()), r#""1.10""#),
        ];
        for (s, expected) in cases {
            assert_eq!(plain_json(&scalar(s)), expected);
        }
    }

    #[test]
    fn a_number_kept_as_written_is_the_float_it_spells() {
        let float = |text: &str| scalar(Scalar::Number(text.into())).to_plain().unwrap();
        assert_eq!(float("1.10"), PlainValue::Float(1.1));
        assert_eq!(float("1e3"), PlainValue::Float(1000.0));
        assert_eq!(float("-0"), PlainValue::Float(-0.0));
        assert_eq!(
            float("123456789012345678901234567890"),
            PlainValue::Float(1.2345678901234568e29)
        );
    }

    #[test]
    fn a_number_no_float_holds_is_not_plain() {
        for s in [
            Scalar::Number("1e999".into()),
            Scalar::Float(f64::NAN),
            Scalar::Float(f64::INFINITY),
        ] {
            let err = scalar(s).to_plain().unwrap_err();
            assert_eq!(err.reason, NotPlainReason::NotFinite);
        }
    }

    #[test]
    fn auto_is_not_plain() {
        let err = scalar(Scalar::Auto).to_plain().unwrap_err();
        assert_eq!(
            err,
            NotPlain {
                reason: NotPlainReason::Auto,
                path: vec![]
            }
        );
        assert_eq!(err.to_string(), "`auto` is not plain data");
    }

    #[test]
    fn a_tuple_is_an_array_or_an_object_by_its_keys() {
        assert_eq!(plain_json(&Value::Tuple(Tuple::new())), "{}");
        assert_eq!(
            plain_json(&Value::Tuple(Tuple::from_unnamed([int(1), int(2)]))),
            "[1,2]"
        );
        assert_eq!(
            plain_json(&Value::Tuple(Tuple::from_named([
                ("a".into(), int(1)),
                ("b".into(), int(2))
            ]))),
            r#"{"a":1,"b":2}"#
        );
        // Positional items come first, then bindings.
        assert_eq!(
            plain_json(&Value::Tuple(mixed())),
            r#"{"0":10,"1":30,"foo":20}"#
        );
        // `(a, b)` and `("0": a, "1": b)` are one tuple, so one array.
        let written = Tuple::from_named([("0".into(), int(1)), ("1".into(), int(2))]);
        assert_eq!(plain_json(&Value::Tuple(written)), "[1,2]");
        // `("1": 2, "0": 1)` keeps its bindings in order as an object.
        let reordered = Tuple::from_named([("1".into(), int(2)), ("0".into(), int(1))]);
        assert_eq!(plain_json(&Value::Tuple(reordered)), r#"{"1":2,"0":1}"#);
    }

    #[test]
    fn scope_and_bindings_project_to_objects() {
        let inner = Scope::from_named([("c".into(), int(3))]);
        let outer = Scope::from_entries([
            (EntryKey::Name("a".into()), Member::Value(int(1))),
            (EntryKey::Name("b".into()), Member::Scope(inner)),
        ]);
        assert_eq!(json(&outer.to_plain().unwrap()), r#"{"a":1,"b":{"c":3}}"#);
    }

    #[test]
    fn tuple_to_plain_is_the_tuple_value_to_plain() {
        let t = mixed();
        assert_eq!(t.to_plain(), Value::Tuple(t).to_plain());
    }

    #[test]
    fn a_node_that_is_not_data_is_named_and_placed() {
        let slot = TypeSlot {
            expr: expr(),
            span: Span::dummy(),
        };
        let hole = Hole {
            matcher: None,
            placement: crate::Placement::Inline,
            data: crate::Data::default(),
            content: None,
            span: Span::dummy(),
        };
        let element = Element {
            name: Name::bare("e"),
            placement: crate::Placement::Inline,
            data: crate::Data::default(),
            content: None,
            id: None,
            connects: vec![],
            span: Span::dummy(),
        };
        let cases = [
            (
                Value::Constructor("enum".into(), Tuple::new()),
                NotPlainReason::Constructor,
                "a constructor",
            ),
            (
                Value::Expr(Expression {
                    expr: expr(),
                    span: Span::dummy(),
                }),
                NotPlainReason::Expr,
                "an expression",
            ),
            (Value::Hole(Box::new(hole)), NotPlainReason::Hole, "a hole"),
            (
                Value::TypeSlot(slot),
                NotPlainReason::TypeSlot,
                "a type slot",
            ),
            (
                Value::Element(Box::new(element)),
                NotPlainReason::Element,
                "an element",
            ),
            (
                Value::Blocks(Vec::<Block>::new()),
                NotPlainReason::Blocks,
                "block content",
            ),
        ];
        for (node, reason, what) in cases {
            let at_root = node.to_plain().unwrap_err();
            assert_eq!(
                at_root,
                NotPlain {
                    reason,
                    path: vec![]
                }
            );
            assert_eq!(at_root.to_string(), format!("{what} is not plain data"));

            let nested = Value::Tuple(Tuple::from_named([(
                "a".into(),
                Value::Tuple(Tuple::from_unnamed([int(1), node])),
            )]));
            let nested = nested.to_plain().unwrap_err();
            assert_eq!(
                nested,
                NotPlain {
                    reason,
                    path: vec!["a".into(), "1".into()]
                }
            );
            assert_eq!(
                nested.to_string(),
                format!("{what} is not plain data (at `a.1`)")
            );
        }
    }

    #[test]
    fn a_type_slot_key_is_not_plain() {
        let slot = TypeSlot {
            expr: expr(),
            span: Span::dummy(),
        };
        let t = Tuple::try_from_parts(
            [int(0)],
            [(EntryKey::TypeSlot(slot), Member::Value(int(1)))],
        )
        .unwrap();
        let wrapped = Value::Tuple(Tuple::from_named([("k".into(), Value::Tuple(t))]));
        let err = wrapped.to_plain().unwrap_err();
        assert_eq!(
            err,
            NotPlain {
                reason: NotPlainReason::TypeSlotKey,
                path: vec!["k".into()]
            }
        );
    }

    #[test]
    fn the_plain_entries_of_a_tuple_are_the_ones_that_are_data() {
        let slot = TypeSlot {
            expr: expr(),
            span: Span::dummy(),
        };
        let ctor = Value::Constructor("enum".into(), Tuple::new());
        let tuple = Tuple::try_from_parts(
            [int(1), ctor.clone(), int(3)],
            [
                (
                    EntryKey::Name("title".into()),
                    Member::Value(scalar(Scalar::Text("T".into()))),
                ),
                (EntryKey::Name("icon".into()), Member::Value(ctor)),
                (
                    EntryKey::Name("mode".into()),
                    Member::Value(scalar(Scalar::Auto)),
                ),
                (EntryKey::TypeSlot(slot), Member::Value(int(7))),
                (
                    EntryKey::Name("nested".into()),
                    Member::Value(Value::Tuple(mixed())),
                ),
            ],
        )
        .unwrap();
        let entries: Vec<(String, String)> = tuple
            .plain_entries()
            .map(|(key, plain)| (key, json(&plain)))
            .collect();
        assert_eq!(
            entries,
            [
                ("0".to_string(), "1".to_string()),
                ("2".into(), "3".into()),
                ("title".into(), r#""T""#.into()),
                ("nested".into(), r#"{"0":10,"1":30,"foo":20}"#.into()),
            ]
        );
        assert!(tuple.to_plain().is_err());
        assert_eq!(Tuple::<Value>::new().plain_entries().count(), 0);
    }
}
