//! Pure cotomet data model: [`Document`], [`Value`], [`Tuple`], and [`TupleEntry`].
//!
//! Unlike [`crate::Value`], which also holds Tomet-only AST constructs
//! (`Expr`, `Hole`, `TypeSlot`, `Blocks`) and [`EntryKey::TypeSlot`](crate::EntryKey::TypeSlot),
//! a cotomet [`Value`] has only the four pure data forms: [`Value::Scalar`],
//! [`Value::Tuple`], [`Value::Constructor`], and [`Value::Element`]. Keys in a
//! [`Tuple`] are plain optional strings (`Option<String>`).
//!
//! =[ Wire ]
//!
//! Every type derives `Serialize` and `Deserialize` (and `JsonSchema` under the
//! `schema` feature) for lossless AST-wire round-tripping, and projects to
//! [`PlainValue`] via [`Value::to_plain`] / [`Tuple::to_plain`].

use crate::plain::{not_plain, scalar_to_plain};
use crate::value::as_position;
use crate::{DuplicateKey, Element, EntryKey, NotPlain, NotPlainReason, PlainValue};
use serde::{Deserialize, Serialize};
use std::borrow::Cow;
use std::fmt;
use tomet_scalar::Scalar;
use tomet_span::Span;

/// A parsed standalone cotomet data document (`.ctmt`) whose body holds pure cotomet [`Value`]s.
pub type Document = crate::Document<Value>;

/// A pure cotomet data value.
///
/// Only the four data forms can be constructed: scalars, tuples, inert
/// constructors, and embedded `@name(...)` elements. Tomet-only constructs
/// (`Expr`, `Hole`, `TypeSlot`, `Blocks`) are excluded at the type level.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "schema", schemars(rename = "CotometValue"))]
pub enum Value {
    /// A scalar value: `none`, `auto`, a boolean, an integer, a float,
    /// a number kept as written, or text. See [`tomet_scalar::Scalar`].
    Scalar(Scalar),
    /// `(a, b, k: v)` -- an ordered run of entries, each with a name or without one.
    /// `()` is the empty tuple and `(x)` is a tuple with one unnamed entry. See [`Tuple`].
    Tuple(Tuple),
    /// `name(a, b, ...)` -- an uninterpreted constructor (`enum(...)`, `rgb(...)`, etc.).
    Constructor(String, Tuple),
    /// An `@`-sigiled element embedded as data (`@icon(flame)`). See [`Element`].
    Element(Box<Element>),
}

/// One entry of a cotomet [`Tuple`]: a [`Value`], with an optional name (`Option<String>`).
///
/// An entry with no key (`None`) is positional; its effective key is its
/// decimal index among the unnamed entries of its tuple.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "schema", schemars(rename = "CotometTupleEntry"))]
pub struct TupleEntry {
    key: Option<String>,
    value: Value,
}

impl TupleEntry {
    /// Creates an unnamed (positional) entry.
    pub fn unnamed(value: Value) -> Self {
        Self { key: None, value }
    }

    /// Creates a named entry.
    pub fn named(name: impl Into<String>, value: Value) -> Self {
        Self {
            key: Some(name.into()),
            value,
        }
    }

    /// The key this entry is written with, or `None` for an unnamed entry.
    pub fn key(&self) -> Option<&str> {
        self.key.as_deref()
    }

    /// The name this entry is written with, or `None` for an unnamed entry.
    pub fn name(&self) -> Option<&str> {
        self.key.as_deref()
    }

    /// Borrows the entry's value.
    pub fn value(&self) -> &Value {
        &self.value
    }

    /// Mutably borrows the entry's value.
    pub fn value_mut(&mut self) -> &mut Value {
        &mut self.value
    }

    /// Consumes this entry and returns its value.
    pub fn into_value(self) -> Value {
        self.value
    }

    /// Consumes this entry and returns `(key, value)`.
    pub fn into_parts(self) -> (Option<String>, Value) {
        (self.key, self.value)
    }
}

/// An ordered run of [`TupleEntry`] items, each with an optional `String` key.
///
/// Enforces the same key invariants as [`crate::Tuple`]:
/// - An entry named with the canonical decimal position it would receive as an
///   unnamed entry (`"0"`, `"1"`, ...) is normalized to an unnamed entry.
/// - No key (named or positional) may appear twice.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(try_from = "TupleWire")]
#[cfg_attr(feature = "schema", schemars(rename = "CotometTuple"))]
pub struct Tuple {
    entries: Vec<TupleEntry>,
    span: Option<Span>,
}

/// Wire representation of [`Tuple`] before key-uniqueness validation.
#[derive(Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "schema", schemars(rename = "CotometTupleWire"))]
struct TupleWire {
    entries: Vec<TupleEntry>,
    span: Option<Span>,
}

impl TryFrom<TupleWire> for Tuple {
    type Error = DuplicateKey;

    fn try_from(wire: TupleWire) -> Result<Self, DuplicateKey> {
        let mut tuple = Self::try_from_entries(wire.entries)?;
        tuple.span = wire.span;
        Ok(tuple)
    }
}

/// Structural equality by entries in written order, ignoring source `span`.
impl PartialEq for Tuple {
    fn eq(&self, other: &Self) -> bool {
        self.entries == other.entries
    }
}

impl Default for Tuple {
    fn default() -> Self {
        Self {
            entries: Vec::new(),
            span: None,
        }
    }
}

impl Tuple {
    /// Creates an empty [`Tuple`] with no span.
    pub fn new() -> Self {
        Self::default()
    }

    /// Builds a tuple from `entries` in order, rejecting any repeated key.
    pub fn try_from_entries(
        entries: impl IntoIterator<Item = TupleEntry>,
    ) -> Result<Self, DuplicateKey> {
        let mut tuple = Self::new();
        for (index, entry) in entries.into_iter().enumerate() {
            tuple
                .try_push(entry)
                .map_err(|duplicate| DuplicateKey { index, ..duplicate })?;
        }
        Ok(tuple)
    }

    /// Appends `entry` at the end, unless its key is already present.
    pub fn try_push(&mut self, entry: TupleEntry) -> Result<(), DuplicateKey> {
        let next = self.unnamed_len();
        let duplicate = |key: String| DuplicateKey {
            key,
            index: self.entries.len(),
        };
        let entry = match &entry.key {
            Some(name) => match as_position(name) {
                Some(position) if position == next => TupleEntry::unnamed(entry.value),
                Some(position) if position < next => {
                    return Err(duplicate(name.clone()));
                }
                _ if self.entries.iter().any(|e| e.name() == Some(name.as_str())) => {
                    return Err(duplicate(name.clone()));
                }
                _ => entry,
            },
            None => entry,
        };
        if entry.key.is_none() {
            let key = next.to_string();
            if self.entries.iter().any(|e| e.name() == Some(key.as_str())) {
                return Err(duplicate(key));
            }
        }
        self.entries.push(entry);
        Ok(())
    }

    /// Builds a tuple from `entries`, panicking if a key is duplicated.
    pub fn from_entries(entries: impl IntoIterator<Item = TupleEntry>) -> Self {
        Self::try_from_entries(entries)
            .unwrap_or_else(|duplicate| panic!("cotomet::Tuple::from_entries: {duplicate}"))
    }

    /// Builds a tuple of unnamed entries.
    pub fn from_unnamed(values: impl IntoIterator<Item = Value>) -> Self {
        Self {
            entries: values.into_iter().map(TupleEntry::unnamed).collect(),
            span: None,
        }
    }

    /// Builds a tuple of named entries, panicking if a key is duplicated.
    pub fn from_named(pairs: impl IntoIterator<Item = (String, Value)>) -> Self {
        Self::from_entries(
            pairs
                .into_iter()
                .map(|(name, value)| TupleEntry::named(name, value)),
        )
    }

    /// Source span where this tuple (or enclosing call) was written, if any.
    pub fn span(&self) -> Option<Span> {
        self.span
    }

    /// Sets the source span of this tuple.
    pub fn set_span(&mut self, span: Span) {
        self.span = Some(span);
    }

    /// Returns this tuple with its source span set to `span`.
    pub fn with_span(mut self, span: Span) -> Self {
        self.span = Some(span);
        self
    }

    /// Total number of entries (named and unnamed).
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Whether the tuple has no entries.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    fn unnamed_len(&self) -> usize {
        self.entries.iter().filter(|e| e.key.is_none()).count()
    }

    /// Whether no entry has a key. True for an empty tuple.
    pub fn has_no_named(&self) -> bool {
        self.entries.iter().all(|e| e.key.is_none())
    }

    /// Whether every entry has a key. True for an empty tuple.
    pub fn has_no_unnamed(&self) -> bool {
        self.entries.iter().all(|e| e.key.is_some())
    }

    /// Index in written order of the entry whose key is `key` (name or decimal position).
    pub fn index_of(&self, key: &str) -> Option<usize> {
        let position = as_position(key);
        let mut seen = 0;
        self.entries.iter().position(|entry| match &entry.key {
            Some(name) => name == key,
            None => {
                seen += 1;
                position == Some(seen - 1)
            }
        })
    }

    /// Value of the entry whose key is `key` (name or decimal position).
    pub fn get(&self, key: &str) -> Option<&Value> {
        self.index_of(key).map(|index| &self.entries[index].value)
    }

    /// Mutable counterpart of [`Tuple::get`].
    pub fn get_mut(&mut self, key: &str) -> Option<&mut Value> {
        self.index_of(key)
            .map(|index| &mut self.entries[index].value)
    }

    /// Whether an entry has the key `key`.
    pub fn contains_key(&self, key: &str) -> bool {
        self.index_of(key).is_some()
    }

    /// The `n`-th entry in written order.
    pub fn nth(&self, n: usize) -> Option<&TupleEntry> {
        self.entries.get(n)
    }

    /// Mutable counterpart of [`Tuple::nth`].
    pub fn nth_mut(&mut self, n: usize) -> Option<&mut TupleEntry> {
        self.entries.get_mut(n)
    }

    /// The `n`-th unnamed entry's value.
    pub fn nth_unnamed(&self, n: usize) -> Option<&Value> {
        self.unnamed().nth(n)
    }

    /// Mutable counterpart of [`Tuple::nth_unnamed`].
    pub fn nth_unnamed_mut(&mut self, n: usize) -> Option<&mut Value> {
        self.entries
            .iter_mut()
            .filter(|e| e.key.is_none())
            .nth(n)
            .map(|e| &mut e.value)
    }

    /// All entries in written order.
    pub fn entries(&self) -> std::slice::Iter<'_, TupleEntry> {
        self.entries.iter()
    }

    /// Owning iterator over all entries in written order.
    pub fn into_entries(self) -> std::vec::IntoIter<TupleEntry> {
        self.entries.into_iter()
    }

    /// Every entry with its effective key in written order (name or decimal position).
    pub fn keyed(&self) -> impl Iterator<Item = (Cow<'_, str>, &Value)> {
        let mut position = 0;
        self.entries.iter().map(move |entry| {
            let key = match &entry.key {
                Some(name) => Cow::Borrowed(name.as_str()),
                None => {
                    position += 1;
                    Cow::Owned((position - 1).to_string())
                }
            };
            (key, &entry.value)
        })
    }

    /// All values in written order.
    pub fn values(&self) -> impl Iterator<Item = &Value> {
        self.entries.iter().map(|e| &e.value)
    }

    /// Mutable counterpart of [`Tuple::values`].
    pub fn values_mut(&mut self) -> impl Iterator<Item = &mut Value> {
        self.entries.iter_mut().map(|e| &mut e.value)
    }

    /// Named entries as `(name, value)` in written order.
    pub fn named(&self) -> impl Iterator<Item = (&str, &Value)> {
        self.entries
            .iter()
            .filter_map(|e| Some((e.name()?, &e.value)))
    }

    /// Mutable counterpart of [`Tuple::named`].
    pub fn named_mut(&mut self) -> impl Iterator<Item = (&str, &mut Value)> {
        self.entries
            .iter_mut()
            .filter_map(|e| e.key.as_deref().map(|k| (k, &mut e.value)))
    }

    /// Owning counterpart of [`Tuple::named`].
    pub fn into_named(self) -> impl Iterator<Item = (String, Value)> {
        self.entries
            .into_iter()
            .filter_map(|e| e.key.map(|k| (k, e.value)))
    }

    /// Unnamed entries' values in written order.
    pub fn unnamed(&self) -> impl Iterator<Item = &Value> {
        self.entries
            .iter()
            .filter_map(|e| e.key.is_none().then_some(&e.value))
    }

    /// Owning counterpart of [`Tuple::unnamed`].
    pub fn into_unnamed(self) -> impl Iterator<Item = Value> {
        self.entries
            .into_iter()
            .filter_map(|e| e.key.is_none().then_some(e.value))
    }

    /// Appends an unnamed entry unless a named entry already claims its position.
    pub fn try_push_unnamed(&mut self, value: Value) -> Result<(), DuplicateKey> {
        self.try_push(TupleEntry::unnamed(value))
    }

    /// Appends a named entry unless `name` is already held.
    pub fn try_push_named(
        &mut self,
        name: impl Into<String>,
        value: Value,
    ) -> Result<(), DuplicateKey> {
        self.try_push(TupleEntry::named(name, value))
    }

    /// Binds `key` to `value` in place, or appends a new named entry.
    pub fn set(&mut self, key: &str, value: Value) {
        match self.index_of(key) {
            Some(index) => self.entries[index].value = value,
            None => self
                .try_push_named(key, value)
                .expect("no entry has this key, so adding it repeats none"),
        }
    }

    /// Renames the entry at `key` to `name` in place.
    pub fn rename(&mut self, key: &str, name: impl Into<String>) -> Result<bool, DuplicateKey> {
        let Some(index) = self.index_of(key) else {
            return Ok(false);
        };
        let mut entries = self.entries.clone();
        entries[index].key = Some(name.into());
        *self = Self::try_from_entries(entries)?;
        Ok(true)
    }

    /// Removes the entry with `key` and returns its value.
    pub fn remove(&mut self, key: &str) -> Option<Value> {
        let index = self.index_of(key)?;
        Some(self.entries.remove(index).value)
    }

    /// Projects this tuple to plain JSON data, or returns [`NotPlain`] on the first non-plain node.
    pub fn to_plain(&self) -> Result<PlainValue, NotPlain> {
        tuple_to_plain(self, &mut Vec::new())
    }

    /// Iterates over entries that are plain data, skipping non-plain entries.
    pub fn plain_entries(&self) -> impl Iterator<Item = (String, PlainValue)> + '_ {
        let mut position = 0;
        self.entries().filter_map(move |entry| {
            let key = match entry.key() {
                Some(name) => name.to_string(),
                None => {
                    position += 1;
                    (position - 1).to_string()
                }
            };
            Some((key, entry.value().to_plain().ok()?))
        })
    }
}

impl IntoIterator for Tuple {
    type Item = TupleEntry;
    type IntoIter = std::vec::IntoIter<TupleEntry>;

    fn into_iter(self) -> Self::IntoIter {
        self.entries.into_iter()
    }
}

impl<'a> IntoIterator for &'a Tuple {
    type Item = &'a TupleEntry;
    type IntoIter = std::slice::Iter<'a, TupleEntry>;

    fn into_iter(self) -> Self::IntoIter {
        self.entries.iter()
    }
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

fn value_to_plain(v: &Value, path: &mut Vec<String>) -> Result<PlainValue, NotPlain> {
    match v {
        Value::Scalar(scalar) => scalar_to_plain(scalar, path),
        Value::Tuple(t) => tuple_to_plain(t, path),
        Value::Constructor(..) => Err(not_plain(NotPlainReason::Constructor, path)),
        Value::Element(_) => Err(not_plain(NotPlainReason::Element, path)),
    }
}

fn tuple_to_plain(t: &Tuple, path: &mut Vec<String>) -> Result<PlainValue, NotPlain> {
    if !t.is_empty() && t.has_no_named() {
        return t
            .values()
            .enumerate()
            .map(|(position, v)| {
                path.push(position.to_string());
                let plain = value_to_plain(v, path);
                path.pop();
                plain
            })
            .collect::<Result<_, _>>()
            .map(PlainValue::Array);
    }
    let mut position = 0;
    let mut object = Vec::with_capacity(t.len());
    for entry in t {
        let key = match entry.key() {
            Some(name) => name.to_string(),
            None => {
                position += 1;
                (position - 1).to_string()
            }
        };
        path.push(key.clone());
        let plain = value_to_plain(entry.value(), path);
        path.pop();
        object.push((key, plain?));
    }
    Ok(PlainValue::Object(object))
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

impl From<TupleEntry> for crate::TupleEntry {
    fn from(entry: TupleEntry) -> Self {
        let value = crate::Value::from(entry.value);
        match entry.key {
            Some(name) => crate::TupleEntry::named(name, value),
            None => crate::TupleEntry::unnamed(value),
        }
    }
}

impl From<Tuple> for crate::Tuple {
    fn from(tuple: Tuple) -> Self {
        let span = tuple.span;
        let out =
            crate::Tuple::from_entries(tuple.entries.into_iter().map(crate::TupleEntry::from));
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
        }
    }
}

/// Error returned when converting a [`crate::Value`] or [`crate::Tuple`] into
/// pure cotomet data fails because it contains a Tomet-only construct.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NotData {
    /// What non-data construct was encountered.
    pub reason: NotDataReason,
    /// Key path from the root to the offending value or tuple. Empty at the root.
    pub path: Vec<String>,
    /// Source span of the offending construct, if known.
    pub span: Option<Span>,
}

/// Why a [`crate::Value`] is not pure cotomet data.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NotDataReason {
    /// An unquoted `{$ ... }`, `$(...)`, or `$name(...)` expression.
    Expr,
    /// A `<?matcher(...)>` hole.
    Hole,
    /// A `<$type(...)>` type slot in value position.
    TypeSlot,
    /// A `<$type(...)>` type slot in tuple key position.
    TypeSlotKey,
    /// `[...]` block content in value position.
    Blocks,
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
            NotDataReason::Blocks => {
                "block content (`[...]`) is not read: this reader reads data only"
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
        crate::Value::Blocks(blocks) => Err(NotData {
            reason: NotDataReason::Blocks,
            path: path.clone(),
            span: blocks.first().map(|b| b.span()),
        }),
    }
}

fn convert_tuple(t: crate::Tuple, path: &mut Vec<String>) -> Result<Tuple, NotData> {
    let span = t.span();
    let mut position = 0usize;
    let mut entries = Vec::with_capacity(t.len());
    for entry in t.into_entries() {
        let (key, value) = entry.into_parts();
        let (key_opt, seg) = match key {
            Some(EntryKey::Name(name)) => {
                let seg = name.clone();
                (Some(name), seg)
            }
            Some(EntryKey::TypeSlot(slot)) => {
                return Err(NotData {
                    reason: NotDataReason::TypeSlotKey,
                    path: path.clone(),
                    span: Some(slot.span),
                });
            }
            None => {
                let seg = position.to_string();
                position += 1;
                (None, seg)
            }
        };
        path.push(seg);
        let converted = convert_value(value, path)?;
        path.pop();
        entries.push(match key_opt {
            Some(name) => TupleEntry::named(name, converted),
            None => TupleEntry::unnamed(converted),
        });
    }
    let out = Tuple::try_from_entries(entries)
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

impl TryFrom<crate::TupleEntry> for TupleEntry {
    type Error = NotData;

    fn try_from(entry: crate::TupleEntry) -> Result<Self, Self::Error> {
        let (key, value) = entry.into_parts();
        let value = Value::try_from(value)?;
        match key {
            Some(EntryKey::Name(name)) => Ok(TupleEntry::named(name, value)),
            Some(EntryKey::TypeSlot(slot)) => Err(NotData {
                reason: NotDataReason::TypeSlotKey,
                path: Vec::new(),
                span: Some(slot.span),
            }),
            None => Ok(TupleEntry::unnamed(value)),
        }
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
        let t = Tuple::from_entries([
            TupleEntry::unnamed(text("first")),
            TupleEntry::named("flag", Value::from(true)),
            TupleEntry::named("count", Value::from(7_i64)),
            TupleEntry::named("ratio", Value::from(2.5_f64)),
            TupleEntry::named("empty", Value::Scalar(Scalar::None)),
            TupleEntry::named(
                "ctor",
                Value::Constructor("rgb".into(), Tuple::from_unnamed([int(1), int(2), int(3)])),
            ),
        ]);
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
        assert_eq!(wrapped.as_tuple().unwrap().named().count(), 5);
        assert_eq!(wrapped.as_tuple().unwrap().unnamed().count(), 1);
    }

    #[test]
    fn tuple_key_rules_and_wire_round_trip() {
        let unnamed = Tuple::from_unnamed([int(1), int(2)]);
        let canonical = Tuple::from_named([("0".into(), int(1)), ("1".into(), int(2))]);
        assert_eq!(unnamed, canonical);
        assert!(canonical.has_no_named());

        let dup =
            Tuple::try_from_entries([TupleEntry::unnamed(int(1)), TupleEntry::named("0", int(2))])
                .unwrap_err();
        assert_eq!((dup.key.as_str(), dup.index), ("0", 1));

        let mixed = Value::Tuple(
            Tuple::try_from_entries([
                TupleEntry::unnamed(int(10)),
                TupleEntry::named("k", text("v")),
            ])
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
    fn converts_to_and_from_tomet_ast_value() {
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
        let pure = Value::Tuple(Tuple::from_named([
            ("s".into(), int(42)),
            (
                "c".into(),
                Value::Constructor("enum".into(), Tuple::from_unnamed([text("a")])),
            ),
            ("e".into(), Value::Element(Box::new(el))),
        ]));

        let ast: crate::Value = pure.clone().into();
        let back = Value::try_from(ast).unwrap();
        assert_eq!(back, pure);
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
                crate::Value::Blocks(Vec::<Block>::new()),
                NotDataReason::Blocks,
                None,
            ),
            (
                crate::Value::Tuple(crate::Tuple::from_entries([crate::TupleEntry::type_slot(
                    slot,
                    crate::Value::Scalar(Scalar::Int(1)),
                )])),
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
    fn plain_projection_works_on_cotomet_values() {
        let v = Value::Tuple(
            Tuple::try_from_entries([
                TupleEntry::named("title", text("T")),
                TupleEntry::named(
                    "tags",
                    Value::Tuple(Tuple::from_unnamed([text("a"), text("b")])),
                ),
            ])
            .unwrap(),
        );
        let plain = v.to_plain().unwrap();
        assert_eq!(
            serde_json::to_string(&plain).unwrap(),
            r#"{"title":"T","tags":["a","b"]}"#
        );
    }
}
