//! Projecting an element's data onto a flat, string-valued attribute map.
//!
//! Every output format Tomet writes into carries element data as string
//! pairs and nothing more -- HTML's `data-*`, Pandoc's `Attr`. A Tomet
//! value is a tree, so something has to give.
//!
//! The rule is @strong[a readable projection plus an exact copy] -- scalars and
//! sequences of scalars keep their own flat entry, and whenever that
//! projection would lose something -- a map anywhere, or a sequence
//! holding one -- the whole group is additionally serialized as JSON
//! under [`EXACT_DATA_KEY`]. A reader that finds that key should prefer
//! it and ignore the projection.
//!
//! Dotted keys (`m.k` for a nested `k` inside `m`) were considered and
//! rejected: a Tomet map key may still contain `.` (via a quoted key such
//! as `"a.tmt"` or a numeric key such as `1.0`), so `m.k` would be ambiguous
//! between a nested lookup and a literal key of that name. Element @em[names]
//! use `.` as a namespace separator, while map keys expand bare `.` paths
//! into nested maps during lowering.

use tomet_ast::{Bindings, ElementView, Member, Tuple, Value};
use tomet_scalar::Scalar;
use tomet_tree::scalar_string;

/// The attribute a consumer should read instead of the flat projection
/// when it is present.
pub const EXACT_DATA_KEY: &str = "tomet-data";

/// The key [`FlatData::into_pairs`] gives a positional group's value.
pub const POSITIONAL_KEY: &str = "value";

/// An element's data, ready for a string-valued attribute map.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct FlatData {
    /// The readable projection: one entry per key whose value survives as
    /// a string. Callers add their own prefix (`data-`) or skip list.
    pub pairs: Vec<(String, String)>,
    /// A positional group's projection -- `@icon(star)` has a value but
    /// no key to hang it on, so it cannot join `pairs`. Callers name it
    /// themselves (the HTML writer calls it `data-value`).
    pub positional: Option<String>,
    /// JSON of the whole of `(args)` and `{value}`, present only when
    /// `pairs` and `positional` together would lose something.
    pub exact: Option<String>,
}

impl FlatData {
    /// The projection plus, when needed, the exact copy under
    /// [`EXACT_DATA_KEY`] -- i.e. everything a caller should emit.
    pub fn into_pairs(self) -> Vec<(String, String)> {
        let mut pairs = self.pairs;
        if let Some(positional) = self.positional {
            pairs.push((POSITIONAL_KEY.to_string(), positional));
        }
        if let Some(exact) = self.exact {
            pairs.push((EXACT_DATA_KEY.to_string(), exact));
        }
        pairs
    }
}

/// Whether `key` can be spliced into an attribute name (`data-{key}`).
///
/// Letters, digits, `_`, `-`, and `.` are safe to splice after `data-`,
/// covering bare identifier keys, numeric keys (`1.0`), and literal dotted
/// keys written quoted (`"a.tmt"`). A key that needs other characters -- a
/// path with `/`, a key with a space, `"` or `>` -- cannot be part of an
/// attribute name, and spliced in it would add attributes of its own. The
/// empty key is the positional marker and is not judged here.
pub fn is_attribute_key(key: &str) -> bool {
    key.chars()
        .all(|c| c.is_alphanumeric() || c == '_' || c == '-' || c == '.')
}

/// Flattens `el`'s `(args)` and `{meta}` for an attribute map.
///
pub fn flatten_element_data(el: ElementView<'_>) -> FlatData {
    flatten_data(el.args(), el.meta())
}

/// Flattens the two groups directly.
///
/// Callers pass `None` for a group the surrounding mapping has already
/// consumed -- a heading's level, a link's target -- so it is not emitted
/// a second time as an attribute.
pub fn flatten_data(args: Option<&Tuple>, value: Option<&Bindings>) -> FlatData {
    let mut pairs = Vec::new();
    let mut positional = None;
    let mut lossy = false;

    if let Some(args) = args {
        for item in args.items() {
            if positional.is_none() {
                match scalar_string(item) {
                    Some(s) => positional = Some(s),
                    None => lossy = true,
                }
            } else {
                lossy = true;
            }
        }
    }

    let mut push_bindings = |bindings: &Bindings| {
        for (key, member) in bindings.entries() {
            match (key.as_name(), member) {
                (Some(k), Member::Value(v)) => match scalar_string(v) {
                    // A key that cannot be spliced into `data-{key}` has no
                    // readable projection; the exact copy carries it.
                    Some(s) if is_attribute_key(k) => pairs.push((k.to_string(), s)),
                    _ => lossy = true,
                },
                _ => lossy = true,
            }
        }
    };

    if let Some(args) = args {
        push_bindings(args.bindings());
    }
    if let Some(meta) = value {
        push_bindings(meta);
    }

    let exact = lossy.then(|| {
        let mut obj = serde_json::Map::new();
        if let Some(args) = args {
            obj.insert("args".to_string(), tuple_to_json(args));
        }
        if let Some(value) = value {
            obj.insert("value".to_string(), bindings_to_json(value));
        }
        serde_json::Value::Object(obj).to_string()
    });

    FlatData {
        pairs,
        positional,
        exact,
    }
}

/// Bindings as a JSON object, keyed by each binding's key string.
pub fn bindings_to_json(bindings: &Bindings) -> serde_json::Value {
    let mut obj = serde_json::Map::new();
    for (key, member) in bindings.entries() {
        obj.insert(key.to_string(), member_to_json(member));
    }
    serde_json::Value::Object(obj)
}

fn member_to_json(member: &Member) -> serde_json::Value {
    match member {
        Member::Value(v) => value_to_json(v),
        Member::Scope(s) => bindings_to_json(s.bindings()),
    }
}

/// A tuple as JSON, by its keys: no entry is `{}`; keys that are `0`, `1`, ... in the order
/// written (every entry unnamed) are an array; anything else is an object keyed by the keys.
pub fn tuple_to_json(tuple: &Tuple) -> serde_json::Value {
    if tuple.is_empty() {
        serde_json::Value::Object(serde_json::Map::new())
    } else if tuple.has_no_bindings() {
        serde_json::Value::Array(tuple.unnamed().map(value_to_json).collect())
    } else {
        let mut obj = serde_json::Map::new();
        for (i, item) in tuple.items().iter().enumerate() {
            obj.insert(i.to_string(), value_to_json(item));
        }
        for (key, member) in tuple.bindings().entries() {
            obj.insert(key.to_string(), member_to_json(member));
        }
        serde_json::Value::Object(obj)
    }
}

/// Converts a Tomet value to JSON, preserving structure exactly.
///
/// `tomet-convert-pandoc`'s own `json_to_value` is this function's
/// inverse, checked against it in `assert_json_round_trip`.
pub fn value_to_json(v: &Value) -> serde_json::Value {
    match v {
        Value::Scalar(s) => match s {
            Scalar::None => serde_json::Value::Null,
            Scalar::Auto => panic!("`auto` has no JSON representation"),
            Scalar::Bool(b) => serde_json::Value::Bool(*b),
            Scalar::Int(i) => serde_json::Value::from(*i),
            Scalar::Float(f) => serde_json::Number::from_f64(*f)
                .map(serde_json::Value::Number)
                // JSON has no NaN or infinity; a string keeps the value
                // visible rather than turning it into null.
                .unwrap_or_else(|| serde_json::Value::String(f.to_string())),
            // JSON here has no arbitrary-precision number, so a kept-as-written number
            // is the `f64` it spells; one beyond an `f64` is its text.
            Scalar::Number(text) => match s.as_number().and_then(serde_json::Number::from_f64) {
                Some(n) => serde_json::Value::Number(n),
                None => serde_json::Value::String(text.clone()),
            },
            Scalar::Text(s) => serde_json::Value::String(s.clone()),
        },
        Value::Tuple(tuple) => tuple_to_json(tuple),
        Value::Constructor(name, args) => {
            let mut obj = serde_json::Map::new();
            obj.insert("call".to_string(), serde_json::Value::String(name.clone()));
            obj.insert("args".to_string(), tuple_to_json(args));
            serde_json::Value::Object(obj)
        }
        // Same shape as `Call` above (a tagged object), since JSON has no
        // element concept either. Only `sigil`/`args` carry over -- a
        // value-embedded element's own `content`/`value`/`children` are
        // rare enough in practice (`@doc.icon("x")` uses none of them)
        // that this isn't worth widening `serde_json` conversions for
        // `Inline`, which has no JSON form anywhere else.
        // A hole exists only in a pattern, which is not data: only its matcher is kept.
        Value::Hole(hole) => {
            let mut obj = serde_json::Map::new();
            obj.insert(
                "hole".to_string(),
                serde_json::Value::String(
                    hole.matcher
                        .as_ref()
                        .map(ToString::to_string)
                        .unwrap_or_default(),
                ),
            );
            serde_json::Value::Object(obj)
        }
        Value::Expr(interp) => {
            let mut obj = serde_json::Map::new();
            obj.insert(
                "interp".to_string(),
                serde_json::Value::String(interp.expr.to_string()),
            );
            serde_json::Value::Object(obj)
        }
        // A type seat exists only in a blueprint, which is not data: only the type, as written,
        // is kept.
        Value::TypeSlot(seat) => {
            let mut obj = serde_json::Map::new();
            obj.insert(
                "type_seat".to_string(),
                serde_json::Value::String(seat.expr.to_string()),
            );
            serde_json::Value::Object(obj)
        }
        Value::Element(el) => {
            let mut obj = serde_json::Map::new();
            let name = el.name.to_string();
            obj.insert("element".to_string(), serde_json::Value::String(name));
            if let Some(args) = &el.data.args {
                obj.insert("args".to_string(), tuple_to_json(args));
            }
            serde_json::Value::Object(obj)
        }
        // Same reasoning as `Element` above: block content has no stable
        // JSON shape anywhere else in the codebase, and an element like
        // `@conflict` that carries it is never flattened through this
        // generic path in practice -- a caller that knows about it reads
        // `a`/`b` directly. A lossy placeholder keeps this exhaustive
        // without inventing a new serialization nothing else uses.
        Value::Blocks(blocks) => serde_json::Value::String(format!("<{} block(s)>", blocks.len())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tomet_ast::{Element, Name};
    use tomet_tree::element_new;

    fn el_with(args: Option<Tuple>, value: Option<Bindings>) -> Element {
        let mut el = element_new(Name::bare("x"));
        el.data.args = args;
        el.data.meta = value;
        el
    }

    fn bindings_named(entries: &[(&str, Value)]) -> Bindings {
        Bindings::from_named(entries.iter().map(|(k, v)| (k.to_string(), v.clone())))
    }

    fn tuple_named(entries: &[(&str, Value)]) -> Tuple {
        Tuple::from_named(entries.iter().map(|(k, v)| (k.to_string(), v.clone())))
    }

    fn map(entries: &[(&str, Value)]) -> Value {
        Value::Tuple(tuple_named(entries))
    }

    #[test]
    fn flat_data_projects_without_an_exact_copy() {
        let el = el_with(
            Some(tuple_named(&[
                ("a", Value::Scalar(Scalar::Int(1))),
                (
                    "tags",
                    Value::Tuple(Tuple::from_unnamed([
                        Value::Scalar(Scalar::Text("p".into())),
                        Value::Scalar(Scalar::Text("q".into())),
                    ])),
                ),
            ])),
            None,
        );
        let data = flatten_element_data(el.as_view());
        assert_eq!(
            data.pairs,
            vec![
                ("a".to_string(), "1".to_string()),
                ("tags".to_string(), "p, q".to_string()),
            ]
        );
        assert_eq!(data.exact, None);
    }

    #[test]
    fn a_nested_map_adds_an_exact_copy_and_is_left_out_of_the_projection() {
        // The bug this exists for: the HTML writer must not emit
        // `data-m=""` and lose `{ k: v }` entirely.
        let el = el_with(
            Some(tuple_named(&[
                ("a", Value::Scalar(Scalar::Int(1))),
                ("m", map(&[("k", Value::Scalar(Scalar::Text("v".into())))])),
            ])),
            None,
        );
        let data = flatten_element_data(el.as_view());
        assert_eq!(data.pairs, vec![("a".to_string(), "1".to_string())]);
        assert_eq!(
            data.exact.as_deref(),
            Some(r#"{"args":{"a":1,"m":{"k":"v"}}}"#)
        );
    }

    #[test]
    fn args_and_value_both_reach_the_exact_copy() {
        let el = el_with(
            Some(tuple_named(&[(
                "url",
                Value::Scalar(Scalar::Text("https://e.com".into())),
            )])),
            Some(bindings_named(&[
                ("id", Value::Scalar(Scalar::Text("b1".into()))),
                (
                    "meta",
                    map(&[("author", Value::Scalar(Scalar::Text("alice".into())))]),
                ),
            ])),
        );
        let data = flatten_element_data(el.as_view());
        assert_eq!(
            data.pairs,
            vec![
                ("url".to_string(), "https://e.com".to_string()),
                ("id".to_string(), "b1".to_string()),
            ]
        );
        assert_eq!(
            data.exact.as_deref(),
            Some(
                r#"{"args":{"url":"https://e.com"},"value":{"id":"b1","meta":{"author":"alice"}}}"#
            )
        );
    }

    #[test]
    fn into_pairs_appends_the_exact_copy() {
        let el = el_with(
            Some(tuple_named(&[(
                "m",
                map(&[("k", Value::Scalar(Scalar::Int(1)))]),
            )])),
            None,
        );
        let pairs = flatten_element_data(el.as_view()).into_pairs();
        assert_eq!(pairs.len(), 1);
        assert_eq!(pairs[0].0, EXACT_DATA_KEY);
    }

    #[test]
    fn a_sequence_of_maps_does_not_project() {
        assert_eq!(
            scalar_string(&Value::Tuple(Tuple::from_unnamed([map(&[(
                "k",
                Value::Scalar(Scalar::Int(1))
            )])]))),
            None
        );
    }

    #[test]
    fn a_list_projects_like_a_sequence() {
        let list = Value::Tuple(Tuple::from_unnamed([
            Value::Scalar(Scalar::Text("a".into())),
            Value::Scalar(Scalar::Text("b".into())),
        ]));
        assert_eq!(scalar_string(&list), Some("a, b".to_string()));

        let json = value_to_json(&list);
        assert_eq!(json, serde_json::json!(["a", "b"]));
    }

    #[test]
    fn empty_tuple_to_json_is_object() {
        let empty = Value::Tuple(Tuple::new());
        assert_eq!(value_to_json(&empty), serde_json::json!({}));
    }
}
