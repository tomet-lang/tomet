//! The data model of values, tuples, scopes, and bindings: [`Value`], [`Tuple`], [`Scope`],
//! [`Bindings`], [`Member`], and [`EntryKey`].

use crate::{Block, Element, Expression, Hole, TypeSlot};
use serde::{Deserialize, Serialize};
use std::borrow::Cow;
use std::fmt;
use tomet_span::Span;

/// What can stand where a value goes: a scalar, a tuple, or a node the parser keeps for a
/// later layer (a constructor, an expression, a hole, a type slot, an element, block content).
///
/// A [`Scope`] is not a [`Value`]: scopes only appear in keyed positions as [`Member::Scope`].
///
/// A scalar value is held in [`Value::Scalar`], wrapping [`tomet_scalar::Scalar`].
///
/// =[ Wire ]
///
/// On the wire a `Value` is what every other AST node is: an externally tagged enum, a variant name
/// and its payload, and it reads back as exactly the variant that was written.
/// `Value::Scalar(Scalar::Int(1))` is `{"Scalar":{"Int":1}}`, `Value::Constructor("enum", args)` is
/// `{"Constructor":["enum", <Tuple>]}`, and a [`Value::TypeSlot`] and a [`Value::Expr`] are as
/// different on the wire as they are in memory. Nothing is lost and nothing is ambiguous, which is
/// what a document needs that is handed to another process and handed back.
///
/// A data consumer that wants `null`, numbers, strings, arrays and objects, and accepts losing
/// what those cannot say, reads the plain-data projection instead: [`Value::to_plain`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub enum Value {
    /// A scalar value: `none`, `auto`, a boolean, an integer, a float,
    /// a number kept as written, or text. See [`tomet_scalar::Scalar`].
    Scalar(tomet_scalar::Scalar),
    /// `(a, b, k: v)` -- a closed container of unnamed positional values followed by keyed
    /// bindings. `()` is the empty tuple and `(x)` is a tuple with one unnamed item. See [`Tuple`].
    Tuple(Tuple),
    /// `name(a, b, ...)` -- an inert constructor the parser did not resolve: a head and its
    /// fields.
    ///
    /// The parser resolves the literal constructors (`string`, `int`, `float`)
    /// to the plain value they stand for. Every other constructor -- `list` (a
    /// type: `list(string)`), `enum`, a typo -- is kept here as an
    /// uninterpreted `String`, the same way the parser never judges a
    /// `::name(...)` connect's name; only `tomet-semantics` knows which of
    /// those are real. `list(a, b)` is not a tuple literal: write `(a, b)`.
    ///
    /// Deliberately not the same mechanism as `$func(args)`'s
    /// `ExprKind::Call`: that callee can itself be a path
    /// expression and is evaluated later, while this is a literal fixed
    /// at parse time. Sharing surface syntax (`name(args)`) is coincidence,
    /// not kinship -- conflating the two would blur which one is
    /// evaluated for a reader of either.
    Constructor(String, Tuple),
    /// `{$ ... }` / `$name(...)` sitting where a value goes -- evaluated later,
    /// so `tomet-semantics` never looks inside it as data. See [`Expression`].
    Expr(Expression),
    /// A `<?matcher(...)>` hole sitting where a value goes. See [`Hole`].
    Hole(Box<Hole>),
    /// A `<$type(...)>` slot sitting where a value goes. See [`TypeSlot`].
    TypeSlot(TypeSlot),
    /// A real, `@`-sigiled element sitting where a value goes --
    /// `::meta(icon: @doc.icon("triangle"))`. Unlike [`Value::Constructor`], this
    /// is the same [`Element`] any other position produces: it has a
    /// `name`, classifies and validates through `Bindings` like any other
    /// element (an unregistered name is still an error here), and can
    /// itself carry `args`/`content`/`meta`. What distinguishes it from a
    /// constructor is exactly the `@` -- a constructor is inert, uninterpreted data
    /// (`tomet-semantics` never looks inside a `Value::Constructor`); an embedded
    /// element is a first-class element that happens to sit in a value
    /// slot: a named `key: @name(...)` value, or an unnamed item in a tuple,
    /// since `Value` is the type those positions share.
    ///
    /// Parsed with `allow_colon_connect: false`: `::name(...)` stays unavailable inside
    /// any value position, deliberately: a `{...}`/`(...)` group is data,
    /// and a connect changes what the *enclosing* element means, which
    /// has no sense for an element that is itself sitting inside a value.
    Element(Box<Element>),
    /// `key: [ ... ]` -- block content (the same grammar as
    /// an element's own `[content]`/`|content` slot) sitting as a named
    /// value inside `(args)`/`{meta}`, e.g. `@conflict(a: [ ... ], b: [
    /// ... ])`. `[...]` means block content uniformly at any
    /// value position, as it does at the element level; a tuple is
    /// `(a, b)`, and `[a, b]` is not a list literal.
    Blocks(Vec<Block>),
}

/// The key of a binding in Tomet: a plain/quoted name, or a type slot (`<$type>`).
///
/// On the wire the two kinds stay apart: `{"Name":"a"}` and `{"TypeSlot":{...}}`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub enum EntryKey {
    Name(String),
    TypeSlot(TypeSlot),
}

impl EntryKey {
    /// Returns the plain name if this key is [`EntryKey::Name`].
    pub fn as_name(&self) -> Option<&str> {
        match self {
            EntryKey::Name(name) => Some(name.as_str()),
            EntryKey::TypeSlot(_) => None,
        }
    }

    /// Returns the type slot if this key is [`EntryKey::TypeSlot`].
    pub fn as_type_slot(&self) -> Option<&TypeSlot> {
        match self {
            EntryKey::TypeSlot(slot) => Some(slot),
            EntryKey::Name(_) => None,
        }
    }

    /// Returns a mutable reference to the type slot if this key is [`EntryKey::TypeSlot`].
    pub fn as_type_slot_mut(&mut self) -> Option<&mut TypeSlot> {
        match self {
            EntryKey::TypeSlot(slot) => Some(slot),
            EntryKey::Name(_) => None,
        }
    }
}

impl fmt::Display for EntryKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            EntryKey::Name(name) => f.write_str(name),
            EntryKey::TypeSlot(slot) => write!(f, "{slot}"),
        }
    }
}

impl From<String> for EntryKey {
    fn from(name: String) -> Self {
        EntryKey::Name(name)
    }
}

impl From<&str> for EntryKey {
    fn from(name: &str) -> Self {
        EntryKey::Name(name.to_string())
    }
}

/// A key in [`Bindings`]: implemented for [`EntryKey`] (Tomet) and [`String`] (cotomet).
pub trait BindingKey: Clone + PartialEq + fmt::Display + From<String> {
    /// Returns the plain key name if this key is a name, or `None` for non-name keys
    /// (such as [`EntryKey::TypeSlot`]).
    fn as_name(&self) -> Option<&str>;
}

impl BindingKey for EntryKey {
    fn as_name(&self) -> Option<&str> {
        EntryKey::as_name(self)
    }
}

impl BindingKey for String {
    fn as_name(&self) -> Option<&str> {
        Some(self.as_str())
    }
}

/// A key written twice in one container: the key, and the index (among the entries given) of the
/// entry that repeats it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DuplicateKey {
    pub key: String,
    pub index: usize,
}

impl fmt::Display for DuplicateKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "duplicate key `{}`", self.key)
    }
}

impl std::error::Error for DuplicateKey {}

/// The decimal a position is written as, if `name` is one: no sign, no leading zero.
pub(crate) fn as_position(name: &str) -> Option<usize> {
    let canonical = name == "0" || (!name.starts_with('0') && !name.is_empty());
    if canonical && name.bytes().all(|b| b.is_ascii_digit()) {
        name.parse().ok()
    } else {
        None
    }
}

/// What sits at a keyed binding slot: either a closed [`Value`](Member::Value) (`k: v`)
/// or an open [`Scope`](Member::Scope) (`k { ... }`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(bound(deserialize = "V: Deserialize<'de>, K: Deserialize<'de> + BindingKey"))]
pub enum Member<V = Value, K = EntryKey> {
    /// A closed value bound with `key: value`.
    Value(V),
    /// An open scope opened with `key { ... }` (or implicitly via dotted keys `a.b: v`).
    Scope(Scope<V, K>),
}

impl<V, K> Member<V, K> {
    /// Whether this member is a [`Member::Value`].
    pub fn is_value(&self) -> bool {
        matches!(self, Member::Value(_))
    }

    /// Whether this member is a [`Member::Scope`].
    pub fn is_scope(&self) -> bool {
        matches!(self, Member::Scope(_))
    }

    /// Borrows the inner value if this member is [`Member::Value`].
    pub fn as_value(&self) -> Option<&V> {
        match self {
            Member::Value(v) => Some(v),
            Member::Scope(_) => None,
        }
    }

    /// Mutably borrows the inner value if this member is [`Member::Value`].
    pub fn as_value_mut(&mut self) -> Option<&mut V> {
        match self {
            Member::Value(v) => Some(v),
            Member::Scope(_) => None,
        }
    }

    /// Borrows the inner scope if this member is [`Member::Scope`].
    pub fn as_scope(&self) -> Option<&Scope<V, K>> {
        match self {
            Member::Scope(s) => Some(s),
            Member::Value(_) => None,
        }
    }

    /// Mutably borrows the inner scope if this member is [`Member::Scope`].
    pub fn as_scope_mut(&mut self) -> Option<&mut Scope<V, K>> {
        match self {
            Member::Scope(s) => Some(s),
            Member::Value(_) => None,
        }
    }

    /// Consumes this member and returns the inner value if it is [`Member::Value`].
    pub fn into_value(self) -> Option<V> {
        match self {
            Member::Value(v) => Some(v),
            Member::Scope(_) => None,
        }
    }

    /// Consumes this member and returns the inner scope if it is [`Member::Scope`].
    pub fn into_scope(self) -> Option<Scope<V, K>> {
        match self {
            Member::Scope(s) => Some(s),
            Member::Value(_) => None,
        }
    }

    /// Transforms every leaf value in this member through `f`, preserving structure and keys.
    pub fn map_values<U>(self, mut f: impl FnMut(V) -> U) -> Member<U, K> {
        self.map_values_ref(&mut f)
    }

    pub(crate) fn map_values_ref<U>(self, f: &mut impl FnMut(V) -> U) -> Member<U, K> {
        match self {
            Member::Value(v) => Member::Value(f(v)),
            Member::Scope(s) => Member::Scope(s.map_values_ref(f)),
        }
    }

    /// Fallibly transforms every leaf value in this member through `f`, preserving structure and keys.
    pub fn try_map_values<U, E>(
        self,
        mut f: impl FnMut(V) -> Result<U, E>,
    ) -> Result<Member<U, K>, E> {
        self.try_map_values_ref(&mut f)
    }

    pub(crate) fn try_map_values_ref<U, E>(
        self,
        f: &mut impl FnMut(V) -> Result<U, E>,
    ) -> Result<Member<U, K>, E> {
        match self {
            Member::Value(v) => Ok(Member::Value(f(v)?)),
            Member::Scope(s) => Ok(Member::Scope(s.try_map_values_ref(f)?)),
        }
    }
}

/// An ordered sequence of distinct `(key, Member)` bindings.
///
/// Shared by [`Scope`] (an open place), the keyed tail of [`Tuple`] (a closed value), and
/// [`Data::meta`](crate::Data::meta) (a node's `{meta}` / `::meta(...)`). Keys are unique and
/// kept in written order.
///
/// =[ Wire ]
///
/// On the wire, `Bindings` is `{"entries": [[key, member], ...]}`. Reading validates that no key
/// is repeated.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(
    try_from = "BindingsWire<V, K>",
    bound(deserialize = "V: Deserialize<'de>, K: Deserialize<'de> + BindingKey")
)]
pub struct Bindings<V = Value, K = EntryKey> {
    entries: Vec<(K, Member<V, K>)>,
}

/// Wire representation of [`Bindings`] before key-uniqueness validation.
#[derive(Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(bound(deserialize = "V: Deserialize<'de>, K: Deserialize<'de> + BindingKey"))]
struct BindingsWire<V, K> {
    entries: Vec<(K, Member<V, K>)>,
}

impl<V, K: BindingKey> TryFrom<BindingsWire<V, K>> for Bindings<V, K> {
    type Error = DuplicateKey;

    fn try_from(wire: BindingsWire<V, K>) -> Result<Self, DuplicateKey> {
        Self::try_from_entries(wire.entries)
    }
}

impl<V, K> Default for Bindings<V, K> {
    fn default() -> Self {
        Self {
            entries: Vec::new(),
        }
    }
}

impl<V, K> Bindings<V, K> {
    /// Creates an empty [`Bindings`].
    pub fn new() -> Self {
        Self::default()
    }

    /// Number of keyed bindings.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Whether there are no bindings.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// All `(key, member)` entries in written order.
    pub fn entries(&self) -> std::slice::Iter<'_, (K, Member<V, K>)> {
        self.entries.iter()
    }

    /// Mutable access to every member alongside its immutable key, in written order.
    pub fn entries_mut(&mut self) -> impl Iterator<Item = (&K, &mut Member<V, K>)> {
        self.entries.iter_mut().map(|(k, m)| (&*k, m))
    }

    /// Owning iteration over all `(key, member)` entries in written order.
    pub fn into_entries(self) -> std::vec::IntoIter<(K, Member<V, K>)> {
        self.entries.into_iter()
    }

    /// The `n`-th binding in written order.
    pub fn nth(&self, n: usize) -> Option<(&K, &Member<V, K>)> {
        self.entries.get(n).map(|(k, m)| (k, m))
    }

    /// Mutable access to the `n`-th binding's member in written order.
    pub fn nth_mut(&mut self, n: usize) -> Option<(&K, &mut Member<V, K>)> {
        self.entries.get_mut(n).map(|(k, m)| (&*k, m))
    }

    /// All members in written order.
    pub fn members(&self) -> impl Iterator<Item = &Member<V, K>> {
        self.entries.iter().map(|(_, m)| m)
    }

    /// Mutable access to all members in written order.
    pub fn members_mut(&mut self) -> impl Iterator<Item = &mut Member<V, K>> {
        self.entries.iter_mut().map(|(_, m)| m)
    }

    /// Transforms every leaf value through `f`, preserving keys and scope structure.
    pub fn map_values<U>(self, mut f: impl FnMut(V) -> U) -> Bindings<U, K> {
        self.map_values_ref(&mut f)
    }

    pub(crate) fn map_values_ref<U>(self, f: &mut impl FnMut(V) -> U) -> Bindings<U, K> {
        Bindings {
            entries: self
                .entries
                .into_iter()
                .map(|(k, m)| (k, m.map_values_ref(f)))
                .collect(),
        }
    }

    /// Fallibly transforms every leaf value through `f`, preserving keys and scope structure.
    pub fn try_map_values<U, E>(
        self,
        mut f: impl FnMut(V) -> Result<U, E>,
    ) -> Result<Bindings<U, K>, E> {
        self.try_map_values_ref(&mut f)
    }

    pub(crate) fn try_map_values_ref<U, E>(
        self,
        f: &mut impl FnMut(V) -> Result<U, E>,
    ) -> Result<Bindings<U, K>, E> {
        let mut entries = Vec::with_capacity(self.entries.len());
        for (k, m) in self.entries {
            entries.push((k, m.try_map_values_ref(f)?));
        }
        Ok(Bindings { entries })
    }
}

impl<V, K: BindingKey> Bindings<V, K> {
    /// Builds [`Bindings`] from `(key, member)` pairs in order, rejecting duplicate keys.
    pub fn try_from_entries(
        entries: impl IntoIterator<Item = (K, Member<V, K>)>,
    ) -> Result<Self, DuplicateKey> {
        let mut bindings = Self::new();
        for (index, (key, member)) in entries.into_iter().enumerate() {
            bindings
                .try_push(key, member)
                .map_err(|dup| DuplicateKey { index, ..dup })?;
        }
        Ok(bindings)
    }

    /// Builds [`Bindings`] from entries known not to repeat a key.
    ///
    /// # Panics
    ///
    /// Panics if a key appears twice.
    pub fn from_entries(entries: impl IntoIterator<Item = (K, Member<V, K>)>) -> Self {
        Self::try_from_entries(entries)
            .unwrap_or_else(|dup| panic!("Bindings::from_entries: {dup}"))
    }

    /// Builds [`Bindings`] from plain `(name, value)` pairs known not to repeat a key.
    ///
    /// # Panics
    ///
    /// Panics if a key appears twice.
    pub fn from_named(pairs: impl IntoIterator<Item = (String, V)>) -> Self {
        Self::from_entries(
            pairs
                .into_iter()
                .map(|(name, value)| (K::from(name), Member::Value(value))),
        )
    }

    /// Appends `(key, member)` unless `key` is already held.
    pub fn try_push(&mut self, key: K, member: Member<V, K>) -> Result<(), DuplicateKey> {
        if self.entries.iter().any(|(existing, _)| existing == &key) {
            return Err(DuplicateKey {
                key: key.to_string(),
                index: self.entries.len(),
            });
        }
        self.entries.push((key, member));
        Ok(())
    }

    /// Appends a value binding unless `key` is already held.
    pub fn try_push_value(&mut self, key: K, value: V) -> Result<(), DuplicateKey> {
        self.try_push(key, Member::Value(value))
    }

    /// Appends a scope binding unless `key` is already held.
    pub fn try_push_scope(&mut self, key: K, scope: Scope<V, K>) -> Result<(), DuplicateKey> {
        self.try_push(key, Member::Scope(scope))
    }

    /// Index of the binding whose plain key name is `name`.
    pub fn index_of(&self, name: &str) -> Option<usize> {
        self.entries.iter().position(|(k, _)| k.as_name() == Some(name))
    }

    /// Index of the binding whose key equals `key`.
    pub fn index_of_key(&self, key: &K) -> Option<usize> {
        self.entries.iter().position(|(k, _)| k == key)
    }

    /// Whether a binding has the plain key name `name`.
    pub fn contains_key(&self, name: &str) -> bool {
        self.index_of(name).is_some()
    }

    /// Whether a binding has the exact key `key`.
    pub fn contains_exact_key(&self, key: &K) -> bool {
        self.index_of_key(key).is_some()
    }

    /// Borrows the member bound to `name`.
    pub fn get(&self, name: &str) -> Option<&Member<V, K>> {
        self.index_of(name).map(|i| &self.entries[i].1)
    }

    /// Mutably borrows the member bound to `name`.
    pub fn get_mut(&mut self, name: &str) -> Option<&mut Member<V, K>> {
        self.index_of(name).map(|i| &mut self.entries[i].1)
    }

    /// Borrows the member bound to exact key `key`.
    pub fn get_by_key(&self, key: &K) -> Option<&Member<V, K>> {
        self.index_of_key(key).map(|i| &self.entries[i].1)
    }

    /// Borrows the value bound to `name`, if present and a [`Member::Value`].
    pub fn get_value(&self, name: &str) -> Option<&V> {
        self.get(name).and_then(Member::as_value)
    }

    /// Mutably borrows the value bound to `name`, if present and a [`Member::Value`].
    pub fn get_value_mut(&mut self, name: &str) -> Option<&mut V> {
        self.get_mut(name).and_then(Member::as_value_mut)
    }

    /// Borrows the scope bound to `name`, if present and a [`Member::Scope`].
    pub fn get_scope(&self, name: &str) -> Option<&Scope<V, K>> {
        self.get(name).and_then(Member::as_scope)
    }

    /// Mutably borrows the scope bound to `name`, if present and a [`Member::Scope`].
    pub fn get_scope_mut(&mut self, name: &str) -> Option<&mut Scope<V, K>> {
        self.get_mut(name).and_then(Member::as_scope_mut)
    }

    /// Binds `name` to `member` in place if present, or appends a new binding at the end.
    pub fn set(&mut self, name: &str, member: Member<V, K>) {
        match self.index_of(name) {
            Some(i) => self.entries[i].1 = member,
            None => self.entries.push((K::from(name.to_string()), member)),
        }
    }

    /// Binds `name` to `Member::Value(value)` in place, or appends it at the end.
    pub fn set_value(&mut self, name: &str, value: V) {
        self.set(name, Member::Value(value));
    }

    /// Binds `name` to `Member::Scope(scope)` in place, or appends it at the end.
    pub fn set_scope(&mut self, name: &str, scope: Scope<V, K>) {
        self.set(name, Member::Scope(scope));
    }

    /// Renames the binding at `old_name` to `new_name` in place.
    /// Returns `Ok(false)` if `old_name` is absent, or `Err(DuplicateKey)` if `new_name` is already taken.
    pub fn rename(&mut self, old_name: &str, new_name: impl Into<String>) -> Result<bool, DuplicateKey> {
        let Some(index) = self.index_of(old_name) else {
            return Ok(false);
        };
        let new_name = new_name.into();
        if old_name == new_name {
            return Ok(true);
        }
        if self.contains_key(&new_name) {
            return Err(DuplicateKey {
                key: new_name,
                index,
            });
        }
        self.entries[index].0 = K::from(new_name);
        Ok(true)
    }

    /// Removes the binding at `name` and returns its member.
    pub fn remove(&mut self, name: &str) -> Option<Member<V, K>> {
        let index = self.index_of(name)?;
        Some(self.entries.remove(index).1)
    }

    /// Named bindings as `(name, &Member)` in written order (skipping non-name keys such as type slots).
    pub fn named(&self) -> impl Iterator<Item = (&str, &Member<V, K>)> {
        self.entries
            .iter()
            .filter_map(|(k, m)| Some((k.as_name()?, m)))
    }

    /// Mutable counterpart of [`Bindings::named`].
    pub fn named_mut(&mut self) -> impl Iterator<Item = (&str, &mut Member<V, K>)> {
        self.entries
            .iter_mut()
            .filter_map(|(k, m)| Some((k.as_name()?, m)))
    }

    /// Named value bindings as `(name, &V)` in written order (skipping scopes and non-name keys).
    pub fn named_values(&self) -> impl Iterator<Item = (&str, &V)> {
        self.entries
            .iter()
            .filter_map(|(k, m)| Some((k.as_name()?, m.as_value()?)))
    }

    /// Mutable counterpart of [`Bindings::named_values`].
    pub fn named_values_mut(&mut self) -> impl Iterator<Item = (&str, &mut V)> {
        self.entries
            .iter_mut()
            .filter_map(|(k, m)| Some((k.as_name()?, m.as_value_mut()?)))
    }
}

impl<V, K> IntoIterator for Bindings<V, K> {
    type Item = (K, Member<V, K>);
    type IntoIter = std::vec::IntoIter<(K, Member<V, K>)>;

    fn into_iter(self) -> Self::IntoIter {
        self.entries.into_iter()
    }
}

impl<'a, V, K> IntoIterator for &'a Bindings<V, K> {
    type Item = &'a (K, Member<V, K>);
    type IntoIter = std::slice::Iter<'a, (K, Member<V, K>)>;

    fn into_iter(self) -> Self::IntoIter {
        self.entries.iter()
    }
}

/// An open named place (`name { ... }`, or the body of a data document): holds [`Bindings`]
/// and all source [`Span`]s where this scope was opened or re-opened, in written order.
///
/// Unlike [`Tuple`], a `Scope` is not a [`Value`]: it has no positional items and may be re-opened
/// across multiple blocks, merging its bindings while recording every opening span.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(bound(deserialize = "V: Deserialize<'de>, K: Deserialize<'de> + BindingKey"))]
pub struct Scope<V = Value, K = EntryKey> {
    bindings: Bindings<V, K>,
    spans: Vec<Span>,
}

/// Structural equality by bindings in written order, ignoring source `spans`.
impl<V: PartialEq, K: PartialEq> PartialEq for Scope<V, K> {
    fn eq(&self, other: &Self) -> bool {
        self.bindings == other.bindings
    }
}

impl<V, K> Default for Scope<V, K> {
    fn default() -> Self {
        Self {
            bindings: Bindings::new(),
            spans: Vec::new(),
        }
    }
}

impl<V, K> Scope<V, K> {
    /// Creates an empty [`Scope`] with no spans.
    pub fn new() -> Self {
        Self::default()
    }

    /// Wraps `bindings` in a [`Scope`] with no spans.
    pub fn from_bindings(bindings: Bindings<V, K>) -> Self {
        Self {
            bindings,
            spans: Vec::new(),
        }
    }

    /// Borrows this scope's [`Bindings`].
    pub fn bindings(&self) -> &Bindings<V, K> {
        &self.bindings
    }

    /// Mutably borrows this scope's [`Bindings`].
    pub fn bindings_mut(&mut self) -> &mut Bindings<V, K> {
        &mut self.bindings
    }

    /// Consumes this scope and returns its [`Bindings`].
    pub fn into_bindings(self) -> Bindings<V, K> {
        self.bindings
    }

    /// All source spans where this scope was opened or re-opened, in written order.
    pub fn spans(&self) -> &[Span] {
        &self.spans
    }

    /// Appends a source span for an opening of this scope.
    pub fn push_span(&mut self, span: Span) {
        self.spans.push(span);
    }

    /// Returns this scope with `span` appended to its opening spans.
    pub fn with_span(mut self, span: Span) -> Self {
        self.spans.push(span);
        self
    }

    /// Returns this scope with its opening spans replaced by `spans`.
    pub fn with_spans(mut self, spans: Vec<Span>) -> Self {
        self.spans = spans;
        self
    }

    /// Number of bindings in this scope.
    pub fn len(&self) -> usize {
        self.bindings.len()
    }

    /// Whether this scope has no bindings.
    pub fn is_empty(&self) -> bool {
        self.bindings.is_empty()
    }

    /// All `(key, member)` entries in written order.
    pub fn entries(&self) -> std::slice::Iter<'_, (K, Member<V, K>)> {
        self.bindings.entries()
    }

    /// Mutable access to every member alongside its immutable key, in written order.
    pub fn entries_mut(&mut self) -> impl Iterator<Item = (&K, &mut Member<V, K>)> {
        self.bindings.entries_mut()
    }

    /// Owning iteration over all `(key, member)` entries in written order.
    pub fn into_entries(self) -> std::vec::IntoIter<(K, Member<V, K>)> {
        self.bindings.into_entries()
    }

    /// Transforms every leaf value in this scope through `f`, preserving keys and spans.
    pub fn map_values<U>(self, mut f: impl FnMut(V) -> U) -> Scope<U, K> {
        self.map_values_ref(&mut f)
    }

    pub(crate) fn map_values_ref<U>(self, f: &mut impl FnMut(V) -> U) -> Scope<U, K> {
        Scope {
            bindings: self.bindings.map_values_ref(f),
            spans: self.spans,
        }
    }

    /// Fallibly transforms every leaf value in this scope through `f`, preserving keys and spans.
    pub fn try_map_values<U, E>(
        self,
        mut f: impl FnMut(V) -> Result<U, E>,
    ) -> Result<Scope<U, K>, E> {
        self.try_map_values_ref(&mut f)
    }

    pub(crate) fn try_map_values_ref<U, E>(
        self,
        f: &mut impl FnMut(V) -> Result<U, E>,
    ) -> Result<Scope<U, K>, E> {
        Ok(Scope {
            bindings: self.bindings.try_map_values_ref(f)?,
            spans: self.spans,
        })
    }
}

impl<V, K: BindingKey> Scope<V, K> {
    /// Builds a [`Scope`] from `(key, member)` pairs, rejecting duplicate keys.
    pub fn try_from_entries(
        entries: impl IntoIterator<Item = (K, Member<V, K>)>,
    ) -> Result<Self, DuplicateKey> {
        Ok(Self::from_bindings(Bindings::try_from_entries(entries)?))
    }

    /// Builds a [`Scope`] from entries known not to repeat a key.
    pub fn from_entries(entries: impl IntoIterator<Item = (K, Member<V, K>)>) -> Self {
        Self::from_bindings(Bindings::from_entries(entries))
    }

    /// Builds a [`Scope`] from plain `(name, value)` pairs known not to repeat a key.
    pub fn from_named(pairs: impl IntoIterator<Item = (String, V)>) -> Self {
        Self::from_bindings(Bindings::from_named(pairs))
    }

    /// Whether a binding has the plain key name `name`.
    pub fn contains_key(&self, name: &str) -> bool {
        self.bindings.contains_key(name)
    }

    /// Borrows the member bound to `name`.
    pub fn get(&self, name: &str) -> Option<&Member<V, K>> {
        self.bindings.get(name)
    }

    /// Mutably borrows the member bound to `name`.
    pub fn get_mut(&mut self, name: &str) -> Option<&mut Member<V, K>> {
        self.bindings.get_mut(name)
    }

    /// Borrows the value bound to `name`, if present and a [`Member::Value`].
    pub fn get_value(&self, name: &str) -> Option<&V> {
        self.bindings.get_value(name)
    }

    /// Mutably borrows the value bound to `name`, if present and a [`Member::Value`].
    pub fn get_value_mut(&mut self, name: &str) -> Option<&mut V> {
        self.bindings.get_value_mut(name)
    }

    /// Borrows the nested scope bound to `name`, if present and a [`Member::Scope`].
    pub fn get_scope(&self, name: &str) -> Option<&Scope<V, K>> {
        self.bindings.get_scope(name)
    }

    /// Mutably borrows the nested scope bound to `name`, if present and a [`Member::Scope`].
    pub fn get_scope_mut(&mut self, name: &str) -> Option<&mut Scope<V, K>> {
        self.bindings.get_scope_mut(name)
    }

    /// Binds `name` to `member` in place, or appends it at the end.
    pub fn set(&mut self, name: &str, member: Member<V, K>) {
        self.bindings.set(name, member);
    }

    /// Binds `name` to `Member::Value(value)` in place, or appends it at the end.
    pub fn set_value(&mut self, name: &str, value: V) {
        self.bindings.set_value(name, value);
    }

    /// Binds `name` to `Member::Scope(scope)` in place, or appends it at the end.
    pub fn set_scope(&mut self, name: &str, scope: Scope<V, K>) {
        self.bindings.set_scope(name, scope);
    }

    /// Removes the binding at `name` and returns its member.
    pub fn remove(&mut self, name: &str) -> Option<Member<V, K>> {
        self.bindings.remove(name)
    }

    /// Renames `old_name` to `new_name` in place.
    pub fn rename(&mut self, old_name: &str, new_name: impl Into<String>) -> Result<bool, DuplicateKey> {
        self.bindings.rename(old_name, new_name)
    }

    /// Named bindings as `(name, &Member)` in written order.
    pub fn named(&self) -> impl Iterator<Item = (&str, &Member<V, K>)> {
        self.bindings.named()
    }

    /// Mutable counterpart of [`Scope::named`].
    pub fn named_mut(&mut self) -> impl Iterator<Item = (&str, &mut Member<V, K>)> {
        self.bindings.named_mut()
    }
}

/// A borrowed reference to the `n`-th item of a [`Tuple`] in written order:
/// positional items first, followed by keyed bindings.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum TupleItem<'a, V = Value, K = EntryKey> {
    Positional(&'a V),
    Binding(&'a K, &'a Member<V, K>),
}

impl<'a, V, K: BindingKey> TupleItem<'a, V, K> {
    /// Returns the key if this item is a keyed binding, or `None` if positional.
    pub fn key(&self) -> Option<&'a K> {
        match self {
            TupleItem::Positional(_) => None,
            TupleItem::Binding(k, _) => Some(k),
        }
    }

    /// Returns the plain name if this item is a named binding.
    pub fn name(&self) -> Option<&'a str> {
        self.key().and_then(BindingKey::as_name)
    }

    /// Returns the value if this item is positional or a [`Member::Value`] binding.
    pub fn as_value(&self) -> Option<&'a V> {
        match self {
            TupleItem::Positional(v) => Some(v),
            TupleItem::Binding(_, m) => m.as_value(),
        }
    }

    /// Returns the scope if this item is a [`Member::Scope`] binding.
    pub fn as_scope(&self) -> Option<&'a Scope<V, K>> {
        match self {
            TupleItem::Positional(_) => None,
            TupleItem::Binding(_, m) => m.as_scope(),
        }
    }
}

/// A closed data container: unnamed positional values (`items`) followed by keyed [`Bindings`].
///
/// The one closed container value in the AST: the fields handed to a head (a nexus's `(args)`, the
/// `(...)` of a [`Value::Constructor`]) or, with no head written, a tuple value of its own.
/// Unnamed values always precede keyed bindings; this invariant is enforced by the struct layout.
///
/// =[ Keys ]
///
/// A key is text, and there is one key space within a tuple: an unnamed item at index `i` has
/// effective key `i` in decimal (`"0"`, `"1"`, ...). Thus `(a, b)` and `("0": a, "1": b)` are the
/// same tuple, `(a, 0: b)` is a duplicate key error, `(5: x)` is a binding with key `"5"`, and
/// `("1": 2, "0": 1)` is distinct from `(1, 2)` because its bindings are written out of positional
/// order.
///
/// =[ Wire ]
///
/// On the wire, a tuple is `{"items": [...], "bindings": {"entries": [...]}, "span": ...}`.
/// Reading applies the same key rules as every constructor.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(
    try_from = "TupleWire<V, K>",
    bound(deserialize = "V: Deserialize<'de>, K: Deserialize<'de> + BindingKey")
)]
pub struct Tuple<V = Value, K = EntryKey> {
    items: Vec<V>,
    bindings: Bindings<V, K>,
    span: Option<Span>,
}

/// Wire representation of [`Tuple`] before key-uniqueness validation.
#[derive(Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(bound(deserialize = "V: Deserialize<'de>, K: Deserialize<'de> + BindingKey"))]
struct TupleWire<V, K> {
    items: Vec<V>,
    bindings: Bindings<V, K>,
    span: Option<Span>,
}

impl<V, K: BindingKey> TryFrom<TupleWire<V, K>> for Tuple<V, K> {
    type Error = DuplicateKey;

    fn try_from(wire: TupleWire<V, K>) -> Result<Self, DuplicateKey> {
        let mut tuple = Self::from_unnamed(wire.items);
        for (key, member) in wire.bindings {
            tuple.try_push_binding(key, member)?;
        }
        tuple.span = wire.span;
        Ok(tuple)
    }
}

/// Structural equality by items and bindings in written order, ignoring source `span`.
impl<V: PartialEq, K: PartialEq> PartialEq for Tuple<V, K> {
    fn eq(&self, other: &Self) -> bool {
        self.items == other.items && self.bindings == other.bindings
    }
}

impl<V, K> Default for Tuple<V, K> {
    fn default() -> Self {
        Self {
            items: Vec::new(),
            bindings: Bindings::new(),
            span: None,
        }
    }
}

impl<V, K> Tuple<V, K> {
    /// Creates an empty [`Tuple`] with no span.
    pub fn new() -> Self {
        Self::default()
    }

    /// Creates a tuple of unnamed positional items. It cannot repeat a key.
    pub fn from_unnamed(values: impl IntoIterator<Item = V>) -> Self {
        Self {
            items: values.into_iter().collect(),
            bindings: Bindings::new(),
            span: None,
        }
    }

    /// Source span where this tuple (or enclosing constructor call) was written, if any.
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

    /// The unnamed positional items slice.
    pub fn items(&self) -> &[V] {
        &self.items
    }

    /// Mutable access to the unnamed positional items slice.
    pub fn items_mut(&mut self) -> &mut [V] {
        &mut self.items
    }

    /// The keyed [`Bindings`] tail of this tuple.
    pub fn bindings(&self) -> &Bindings<V, K> {
        &self.bindings
    }

    /// Mutable access to each keyed binding's member alongside its immutable key.
    pub fn binding_entries_mut(&mut self) -> impl Iterator<Item = (&K, &mut Member<V, K>)> {
        self.bindings.entries_mut()
    }

    /// Consumes this tuple into `(items, bindings)`.
    pub fn into_parts(self) -> (Vec<V>, Bindings<V, K>) {
        (self.items, self.bindings)
    }

    /// Total number of items (positional items plus keyed bindings).
    pub fn len(&self) -> usize {
        self.items.len() + self.bindings.len()
    }

    /// Whether this tuple has neither positional items nor keyed bindings.
    pub fn is_empty(&self) -> bool {
        self.items.is_empty() && self.bindings.is_empty()
    }

    /// Whether this tuple has no keyed bindings. True for an empty tuple.
    pub fn has_no_bindings(&self) -> bool {
        self.bindings.is_empty()
    }

    /// Whether this tuple has no positional items. True for an empty tuple.
    pub fn has_no_items(&self) -> bool {
        self.items.is_empty()
    }

    /// The `n`-th item in written order (`items` first, then `bindings`).
    pub fn item(&self, n: usize) -> Option<TupleItem<'_, V, K>> {
        if n < self.items.len() {
            Some(TupleItem::Positional(&self.items[n]))
        } else {
            self.bindings
                .nth(n - self.items.len())
                .map(|(k, m)| TupleItem::Binding(k, m))
        }
    }

    /// The `n`-th unnamed positional item.
    pub fn nth_unnamed(&self, n: usize) -> Option<&V> {
        self.items.get(n)
    }

    /// Mutable counterpart of [`Tuple::nth_unnamed`].
    pub fn nth_unnamed_mut(&mut self, n: usize) -> Option<&mut V> {
        self.items.get_mut(n)
    }

    /// Unnamed positional items in written order.
    pub fn unnamed(&self) -> std::slice::Iter<'_, V> {
        self.items.iter()
    }

    /// Owning iteration over unnamed positional items in written order.
    pub fn into_unnamed(self) -> std::vec::IntoIter<V> {
        self.items.into_iter()
    }

    /// Transforms every leaf value in this tuple (positional items and nested bindings/scopes)
    /// through `f`, preserving keys and spans.
    pub fn map_values<U>(self, mut f: impl FnMut(V) -> U) -> Tuple<U, K> {
        Tuple {
            items: self.items.into_iter().map(&mut f).collect(),
            bindings: self.bindings.map_values_ref(&mut f),
            span: self.span,
        }
    }

    /// Fallibly transforms every leaf value in this tuple through `f`, preserving keys and spans.
    pub fn try_map_values<U, E>(
        self,
        mut f: impl FnMut(V) -> Result<U, E>,
    ) -> Result<Tuple<U, K>, E> {
        let mut items = Vec::with_capacity(self.items.len());
        for v in self.items {
            items.push(f(v)?);
        }
        let bindings = self.bindings.try_map_values_ref(&mut f)?;
        Ok(Tuple {
            items,
            bindings,
            span: self.span,
        })
    }
}

impl<V, K: BindingKey> Tuple<V, K> {
    /// Builds a tuple from positional items and keyed bindings, validating key uniqueness and
    /// normalizing leading positional numeric bindings (`"0"`, `"1"`, ...) into `items`.
    pub fn try_from_parts(
        items: impl IntoIterator<Item = V>,
        bindings: impl IntoIterator<Item = (K, Member<V, K>)>,
    ) -> Result<Self, DuplicateKey> {
        let mut tuple = Self::from_unnamed(items);
        for (key, member) in bindings {
            tuple.try_push_binding(key, member)?;
        }
        Ok(tuple)
    }

    /// Builds a tuple from keyed `(key, member)` entries, applying tuple numeric-key normalization
    /// and rejecting duplicate keys.
    pub fn try_from_bindings(
        bindings: impl IntoIterator<Item = (K, Member<V, K>)>,
    ) -> Result<Self, DuplicateKey> {
        Self::try_from_parts(std::iter::empty(), bindings)
    }

    /// Builds a tuple of named values, applying tuple numeric-key rules.
    ///
    /// # Panics
    ///
    /// Panics if a key appears twice.
    pub fn from_named(pairs: impl IntoIterator<Item = (String, V)>) -> Self {
        Self::try_from_bindings(
            pairs
                .into_iter()
                .map(|(name, value)| (K::from(name), Member::Value(value))),
        )
        .unwrap_or_else(|dup| panic!("Tuple::from_named: {dup}"))
    }

    /// Appends an unnamed positional item, unless a binding already claims its decimal position.
    pub fn try_push_item(&mut self, value: V) -> Result<(), DuplicateKey> {
        let pos_key = self.items.len().to_string();
        if self.bindings.contains_key(&pos_key) {
            return Err(DuplicateKey {
                key: pos_key,
                index: self.len(),
            });
        }
        self.items.push(value);
        Ok(())
    }

    /// Appends a keyed binding, applying tuple numeric-key rules:
    /// - If `key` is a canonical decimal position `< self.items.len()`, returns [`DuplicateKey`].
    /// - If `key` is `self.items.len()` with `self.bindings.is_empty()` and `member` is
    ///   [`Member::Value`], normalizes it into `self.items`.
    /// - Otherwise appends to `self.bindings`, rejecting duplicate keys.
    pub fn try_push_binding(&mut self, key: K, member: Member<V, K>) -> Result<(), DuplicateKey> {
        if let Some(name) = key.as_name()
            && let Some(pos) = as_position(name)
        {
            if pos < self.items.len() {
                return Err(DuplicateKey {
                    key: name.to_string(),
                    index: self.len(),
                });
            }
            if pos == self.items.len()
                && self.bindings.is_empty()
                && let Member::Value(v) = member
            {
                self.items.push(v);
                return Ok(());
            }
        }
        let next_index = self.len();
        self.bindings
            .try_push(key, member)
            .map_err(|dup| DuplicateKey {
                index: next_index,
                ..dup
            })
    }

    /// Appends a named value binding, rejecting duplicate keys.
    pub fn try_push_named(&mut self, name: impl Into<String>, value: V) -> Result<(), DuplicateKey> {
        self.try_push_binding(K::from(name.into()), Member::Value(value))
    }

    /// Whether a positional item or keyed binding has the key `key` (name or decimal position).
    pub fn contains_key(&self, key: &str) -> bool {
        as_position(key).is_some_and(|p| p < self.items.len()) || self.bindings.contains_key(key)
    }

    /// Borrows the value at `key` (a decimal position in `items`, or a [`Member::Value`] in `bindings`).
    pub fn get(&self, key: &str) -> Option<&V> {
        if let Some(pos) = as_position(key)
            && pos < self.items.len()
        {
            return Some(&self.items[pos]);
        }
        self.bindings.get_value(key)
    }

    /// Alias for [`Tuple::get`].
    pub fn get_value(&self, key: &str) -> Option<&V> {
        self.get(key)
    }

    /// Mutable counterpart of [`Tuple::get`].
    pub fn get_mut(&mut self, key: &str) -> Option<&mut V> {
        if let Some(pos) = as_position(key)
            && pos < self.items.len()
        {
            return Some(&mut self.items[pos]);
        }
        self.bindings.get_value_mut(key)
    }

    /// Alias for [`Tuple::get_mut`].
    pub fn get_value_mut(&mut self, key: &str) -> Option<&mut V> {
        self.get_mut(key)
    }

    /// Borrows the scope bound to `key` in `bindings`, if present and a [`Member::Scope`].
    pub fn get_scope(&self, key: &str) -> Option<&Scope<V, K>> {
        self.bindings.get_scope(key)
    }

    /// Mutably borrows the scope bound to `key` in `bindings`, if present and a [`Member::Scope`].
    pub fn get_scope_mut(&mut self, key: &str) -> Option<&mut Scope<V, K>> {
        self.bindings.get_scope_mut(key)
    }

    /// Borrows the keyed binding member at `key` (searching `bindings` only).
    pub fn get_binding(&self, key: &str) -> Option<&Member<V, K>> {
        self.bindings.get(key)
    }

    /// Mutably borrows the keyed binding member at `key` (searching `bindings` only).
    pub fn get_binding_mut(&mut self, key: &str) -> Option<&mut Member<V, K>> {
        self.bindings.get_mut(key)
    }

    /// Binds `key` to `value`: updates in place if `key` exists (in `items` or `bindings`),
    /// otherwise appends via [`Tuple::try_push_named`].
    pub fn set(&mut self, key: &str, value: V) {
        if let Some(pos) = as_position(key)
            && pos < self.items.len()
        {
            self.items[pos] = value;
            return;
        }
        if let Some(slot) = self.bindings.get_mut(key) {
            *slot = Member::Value(value);
            return;
        }
        self.try_push_named(key, value)
            .expect("key is absent so pushing cannot repeat a key");
    }

    /// Binds `key` to `member`: updates in place if `key` exists, or appends to `bindings`.
    pub fn set_member(&mut self, key: &str, member: Member<V, K>) {
        if let Some(pos) = as_position(key)
            && pos < self.items.len()
        {
            match member {
                Member::Value(v) => {
                    self.items[pos] = v;
                    return;
                }
                Member::Scope(_) => {
                    self.items.remove(pos);
                    self.bindings.set(key, member);
                    return;
                }
            }
        }
        if let Some(slot) = self.bindings.get_mut(key) {
            *slot = member;
            return;
        }
        self.try_push_binding(K::from(key.to_string()), member)
            .expect("key is absent so pushing cannot repeat a key");
    }

    /// Renames the entry at `key` to `new_name`.
    /// Returns `Ok(false)` if `key` is absent, or `Err(DuplicateKey)` if `new_name` is already taken.
    pub fn rename(&mut self, key: &str, new_name: impl Into<String>) -> Result<bool, DuplicateKey>
    where
        V: Clone,
    {
        let new_name = new_name.into();
        if let Some(pos) = as_position(key)
            && pos < self.items.len()
        {
            if key == new_name {
                return Ok(true);
            }
            let mut items = self.items.clone();
            let val = items.remove(pos);
            let mut bindings = self.bindings.clone();
            bindings.try_push_value(K::from(new_name), val)?;
            let mut rebuilt = Self::try_from_parts(items, bindings)?;
            rebuilt.span = self.span;
            *self = rebuilt;
            return Ok(true);
        }
        if let Some(index) = self.bindings.index_of(key) {
            if key == new_name {
                return Ok(true);
            }
            if let Some(pos) = as_position(&new_name)
                && pos < self.items.len()
            {
                return Err(DuplicateKey {
                    key: new_name,
                    index: self.items.len() + index,
                });
            }
            let mut bindings = self.bindings.clone();
            bindings.rename(key, new_name)?;
            let mut rebuilt = Self::try_from_parts(self.items.clone(), bindings)?;
            rebuilt.span = self.span;
            *self = rebuilt;
            return Ok(true);
        }
        Ok(false)
    }

    /// Removes the entry at `key` (positional or keyed) and returns it as a [`Member`].
    /// Removing a positional item shifts subsequent positional items down by one.
    pub fn remove(&mut self, key: &str) -> Option<Member<V, K>> {
        if let Some(pos) = as_position(key)
            && pos < self.items.len()
        {
            return Some(Member::Value(self.items.remove(pos)));
        }
        self.bindings.remove(key)
    }

    /// Iterates over every item with its effective key string in written order:
    /// positional indices `"0"`, `"1"`, ... first, then binding keys.
    pub fn keyed(&self) -> impl Iterator<Item = (Cow<'_, str>, TupleItem<'_, V, K>)> {
        let pos_iter = self.items.iter().enumerate().map(|(i, v)| {
            (Cow::Owned(i.to_string()), TupleItem::Positional(v))
        });
        let bind_iter = self.bindings.entries().map(|(k, m)| {
            let key = match k.as_name() {
                Some(name) => Cow::Borrowed(name),
                None => Cow::Owned(k.to_string()),
            };
            (key, TupleItem::Binding(k, m))
        });
        pos_iter.chain(bind_iter)
    }
}

impl Value {
    /// The scalar this value is, if it is one.
    pub fn as_scalar(&self) -> Option<&tomet_scalar::Scalar> {
        match self {
            Value::Scalar(s) => Some(s),
            _ => None,
        }
    }
}

impl From<tomet_scalar::Scalar> for Value {
    fn from(s: tomet_scalar::Scalar) -> Self {
        Value::Scalar(s)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Block, Data, Element, Expression, Hole, Name, Paragraph, Placement};
    use serde_json::json;
    use tomet_span::Span;

    fn int(n: i64) -> Value {
        Value::Scalar(tomet_scalar::Scalar::Int(n))
    }

    fn text(s: &str) -> Value {
        Value::Scalar(tomet_scalar::Scalar::Text(s.into()))
    }

    fn ident(name: &str) -> crate::Expr {
        crate::Expr {
            kind: crate::ExprKind::Identifier(name.into()),
            span: Span::dummy(),
        }
    }

    fn slot(name: &str) -> TypeSlot {
        TypeSlot {
            expr: ident(name),
            span: Span::dummy(),
        }
    }

    fn wire<T: Serialize>(value: &T) -> serde_json::Value {
        serde_json::to_value(value).unwrap()
    }

    fn round_trip<T: Serialize + serde::de::DeserializeOwned + PartialEq + fmt::Debug>(
        value: &T,
    ) -> T {
        let written = serde_json::to_string(value).unwrap();
        let read: T = serde_json::from_str(&written).unwrap();
        assert_eq!(&read, value);
        assert_eq!(serde_json::to_string(&read).unwrap(), written);
        read
    }

    #[test]
    fn a_key_left_out_and_the_same_key_written_are_one_tuple() {
        let unnamed: Tuple = Tuple::from_unnamed([int(1), int(2)]);
        let written: Tuple = Tuple::from_named([("0".into(), int(1)), ("1".into(), int(2))]);
        assert_eq!(unnamed, written);
        assert!(written.has_no_bindings());
        assert_eq!(written.items().len(), 2);
    }

    #[test]
    fn the_same_keys_in_another_order_are_another_tuple() {
        // `("1": 2, "0": 1)`: out-of-order numeric keys stay in `bindings`, distinct from `(1, 2)`.
        let reordered: Tuple = Tuple::from_named([("1".into(), int(2)), ("0".into(), int(1))]);
        assert_ne!(reordered, Tuple::from_unnamed([int(1), int(2)]));
        assert!(reordered.has_no_items());
        assert_eq!(reordered.item(0).and_then(|i| i.name()), Some("1"));
        assert_eq!(reordered.item(1).and_then(|i| i.name()), Some("0"));
        assert_eq!(reordered.get("0"), Some(&int(1)));
        assert_eq!(reordered.get("1"), Some(&int(2)));
        round_trip(&reordered);
    }

    #[test]
    fn a_key_is_held_once() {
        // `(a, 0: b)` is a duplicate key error.
        let mut t: Tuple = Tuple::from_unnamed([int(1)]);
        let err = t.try_push_named("0", int(2)).unwrap_err();
        assert_eq!((err.key.as_str(), err.index), ("0", 1));

        // Duplicate binding key.
        let err = Tuple::try_from_bindings([
            (EntryKey::Name("a".into()), Member::Value(int(1))),
            (EntryKey::Name("a".into()), Member::Value(int(2))),
        ])
        .unwrap_err();
        assert_eq!((err.key.as_str(), err.index), ("a", 1));

        // `(5: x)` is key `"5"` in `bindings`.
        let sparse: Tuple = Tuple::from_named([("5".into(), int(42))]);
        assert!(sparse.has_no_items());
        assert_eq!(sparse.get("5"), Some(&int(42)));

        // Non-canonical numeric keys are ordinary names.
        let mut padded: Tuple = Tuple::from_unnamed([int(2)]);
        padded.try_push_named("00", int(1)).unwrap();
        padded.try_push_named("404", int(3)).unwrap();
        assert_eq!(padded.get("00"), Some(&int(1)));
        assert_eq!(padded.get("0"), Some(&int(2)));
        assert_eq!(padded.get("404"), Some(&int(3)));
    }

    #[test]
    fn removing_an_unnamed_item_moves_the_ones_after_it() {
        let mut t = Tuple::try_from_parts(
            [int(1), int(2), int(3)],
            [(EntryKey::Name("k".into()), Member::Value(int(9)))],
        )
        .unwrap();
        assert_eq!(t.remove("0"), Some(Member::Value(int(1))));
        assert_eq!(t.get("0"), Some(&int(2)));
        assert_eq!(t.get("1"), Some(&int(3)));
        assert_eq!(t.remove("k"), Some(Member::Value(int(9))));
        assert!(t.has_no_bindings());
        let keys: Vec<String> = t.keyed().map(|(k, _)| k.into_owned()).collect();
        assert_eq!(keys, ["0", "1"]);
    }

    #[test]
    fn item_returns_written_order_items_then_bindings() {
        let scope = Scope::from_named([("c".into(), int(3))]).with_span(Span::new(10, 20));
        let t = Tuple::try_from_parts(
            [int(1)],
            [
                (EntryKey::Name("a".into()), Member::Value(int(2))),
                (EntryKey::Name("b".into()), Member::Scope(scope.clone())),
            ],
        )
        .unwrap();
        assert_eq!(t.len(), 3);
        assert_eq!(t.item(0), Some(TupleItem::Positional(&int(1))));
        assert_eq!(t.item(1).and_then(|i| i.name()), Some("a"));
        assert_eq!(t.item(1).and_then(|i| i.as_value()), Some(&int(2)));
        assert_eq!(t.item(2).and_then(|i| i.name()), Some("b"));
        assert_eq!(t.item(2).and_then(|i| i.as_scope()), Some(&scope));
        assert_eq!(t.item(3), None);
    }

    #[test]
    fn scope_equality_ignores_spans_and_wire_preserves_them() {
        let s1: Scope =
            Scope::from_named([("a".into(), int(1))]).with_spans(vec![Span::new(0, 5), Span::new(10, 15)]);
        let s2: Scope = Scope::from_named([("a".into(), int(1))]);
        assert_eq!(s1, s2);

        let rt = round_trip(&s1);
        assert_eq!(rt.spans().len(), 2);
        assert!(rt.spans()[0].exact_eq(&Span::new(0, 5)));
        assert!(rt.spans()[1].exact_eq(&Span::new(10, 15)));
    }

    #[test]
    fn two_spellings_of_one_tuple_are_one_wire() {
        let unnamed = Value::Tuple(Tuple::from_unnamed([int(1), int(2)]));
        let written = Value::Tuple(Tuple::from_named([
            ("0".to_string(), int(1)),
            ("1".to_string(), int(2)),
        ]));
        assert_eq!(wire(&unnamed), wire(&written));
        assert_eq!(
            wire(&unnamed),
            json!({"Tuple": {
                "items": [
                    {"Scalar": {"Int": 1}},
                    {"Scalar": {"Int": 2}},
                ],
                "bindings": {"entries": []},
                "span": null
            }})
        );
        // Leading numeric keys in `bindings` with empty `items` normalize into `items`.
        let read: Value = serde_json::from_value(json!({"Tuple": {
            "items": [],
            "bindings": {"entries": [
                [{"Name": "0"}, {"Value": {"Scalar": {"Int": 1}}}],
                [{"Name": "1"}, {"Value": {"Scalar": {"Int": 2}}}],
            ]},
            "span": null
        }}))
        .unwrap();
        assert_eq!(read, unnamed);
        assert_eq!(wire(&read), wire(&unnamed));
    }

    #[test]
    fn tuple_and_bindings_wire_reject_duplicate_keys() {
        let dup_bindings = serde_json::from_value::<Bindings>(json!({"entries": [
            [{"Name": "a"}, {"Value": {"Scalar": "None"}}],
            [{"Name": "a"}, {"Value": {"Scalar": "None"}}],
        ]}));
        assert!(
            dup_bindings
                .unwrap_err()
                .to_string()
                .contains("duplicate key `a`")
        );

        let dup_pos = serde_json::from_value::<Tuple>(json!({
            "items": [{"Scalar": "None"}],
            "bindings": {"entries": [
                [{"Name": "0"}, {"Value": {"Scalar": "None"}}],
            ]},
            "span": {"start": 1, "end": 4}
        }));
        assert!(
            dup_pos
                .unwrap_err()
                .to_string()
                .contains("duplicate key `0`")
        );
    }

    #[test]
    fn what_used_to_look_alike_is_told_apart() {
        let args = Tuple::from_unnamed([int(1), int(2)]);
        let ctor = Value::Constructor("enum".into(), args.clone());
        let lookalike = Value::Tuple(Tuple::from_named([
            ("constructor".into(), text("enum")),
            ("args".into(), Value::Tuple(args)),
        ]));
        assert_ne!(ctor, lookalike);
        assert_ne!(wire(&ctor), wire(&lookalike));
        assert_eq!(round_trip(&ctor), ctor);
        assert_eq!(round_trip(&lookalike), lookalike);

        let expr = Value::Expr(Expression {
            expr: ident("int"),
            span: Span::dummy(),
        });
        let type_slot = Value::TypeSlot(slot("int"));
        assert_ne!(wire(&expr), wire(&type_slot));
        assert!(matches!(round_trip(&expr), Value::Expr(_)));
        assert!(matches!(round_trip(&type_slot), Value::TypeSlot(_)));

        let blocks = Value::Blocks(vec![Block::Paragraph(Paragraph {
            content: vec![],
            span: Span::dummy(),
        })]);
        let empty_blocks = Value::Blocks(vec![]);
        let empty_tuple = Value::Tuple(Tuple::new());
        assert_eq!(wire(&empty_blocks), json!({"Blocks": []}));
        assert!(matches!(round_trip(&blocks), Value::Blocks(b) if b.len() == 1));
        assert!(matches!(round_trip(&empty_blocks), Value::Blocks(b) if b.is_empty()));
        assert!(matches!(round_trip(&empty_tuple), Value::Tuple(t) if t.is_empty()));

        let hole = Value::Hole(Box::new(Hole {
            matcher: Some(Name::bare("m")),
            placement: Placement::Inline,
            data: Data::default(),
            content: None,
            span: Span::dummy(),
        }));
        let element = Value::Element(Box::new(Element {
            name: Name::namespaced("doc", "icon"),
            placement: Placement::Inline,
            data: Data {
                args: Some(Tuple::from_unnamed([text("triangle")])),
                meta: None,
            },
            content: None,
            id: None,
            connects: vec![],
            span: Span::dummy(),
        }));
        assert!(matches!(round_trip(&hole), Value::Hole(_)));
        assert_eq!(round_trip(&element), element);
        assert_ne!(wire(&hole), wire(&element));
    }

    #[test]
    fn generic_tuple_preserves_rules_for_custom_type() {
        let unnamed: Tuple<i32> = Tuple::from_unnamed([10, 20]);
        let canonical_named: Tuple<i32> =
            Tuple::from_named([("0".into(), 10), ("1".into(), 20)]);
        assert_eq!(unnamed, canonical_named);
        assert!(canonical_named.has_no_bindings());
        assert_eq!(unnamed.get("0"), Some(&10));
        assert_eq!(unnamed.get("1"), Some(&20));

        let mapped = unnamed.map_values(|n| n * 2);
        assert_eq!(mapped.get("0"), Some(&20));
        assert_eq!(mapped.get("1"), Some(&40));
    }

    #[test]
    fn type_slot_entry_key_preserves_key_and_rejects_duplicates() {
        let s = slot("string");
        let tuple = Tuple::try_from_bindings([(EntryKey::TypeSlot(s.clone()), Member::Value(42))])
            .unwrap();
        assert!(!tuple.has_no_bindings());
        assert!(tuple.has_no_items());
        let keys: Vec<String> = tuple.keyed().map(|(k, _)| k.into_owned()).collect();
        assert_eq!(keys, ["<$string>"]);

        let dup = Tuple::try_from_bindings([
            (EntryKey::TypeSlot(s.clone()), Member::Value(1)),
            (EntryKey::TypeSlot(s), Member::Value(2)),
        ]);
        assert!(dup.is_err());
    }
}
