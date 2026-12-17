//! =[ serde_cotomet ]
//!
//! Serde support for cotomet: read a cotomet document into a Rust type and write a
//! Rust type out as one. The language itself is `cotomet`; depend on
//! `cotomet` instead unless you are a crate below it.
//!
//! [`Value`] is [`tomet_ast::cotomet::Value`] (`Scalar`, `Tuple`, `Constructor`, `Element`,
//! `Blocks`). Parsing via [`from_str`] and [`from_str_with_header`] runs in
//! a single pass through [`tomet_ast_parser::parse_cotomet_document_or_value`], accepting
//! full `.ctmt` documents (optional leading `::declaration` headers, `name { ... }`
//! scopes, and bare dotted keys) as well as standalone values.
//!
//! - **Maps & Scopes**: `book { ... }`, `ui.markers { ... }`, and bare dotted keys
//!   (`ui.markers.enable: true`) expand into nested tuples before deserialization.
//!   When writing values out, [`to_string`] / [`print_value`] delegate to
//!   `cotomet_print` to emit non-empty nested all-named maps inside scope contexts
//!   as 2-space indented `name { ... }` blocks, while empty tuples stay `key: ()`
//!   and positional/mixed tuples and call arguments stay inline `(...)`. Literal map
//!   keys containing `.` (such as `"a.tmt"`) are quoted so `to_string` -> `from_str`
//!   round-trips without unintended path expansion, while numeric keys (`1.0`) stay
//!   bare in `key: value` entries and are quoted when emitted as scope heads
//!   (`"1.0" { ... }`).
//! - **Structs**: deserialize from tuples with positional (unnamed) entries bound to
//!   fields in declaration order followed by named entries (`(status, label: "Status")`).
//! - **Enums**: unit variants map to bare text (`Point`), while newtype, tuple, and
//!   struct variants map to `Call` values (`Blur(5)`, `Rgb(255, 128, 0)`,
//!   `Icon(flame, color: "#f97316")`).
//! - **Content**: `key: | prose` (or `key: [...]`) reads as a string, the Tomet text it holds
//!   (each paragraph's lines on lines of their own, paragraphs parted by an empty line). A Rust
//!   string is always written as a scalar.
//!
//! =[ Key Functions ]
//!
//! - (from_str) Parse a cotomet data document or standalone value into a Rust type via Serde.
//! - (from_str_with_header) Parse a cotomet data document into its leading `::declaration` headers and deserialized body.
//! - (to_string) Render a Rust type into cotomet data text via Serde.
//! - (from_value) Convert a [`Value`] into a Rust type via Serde deserializer.
//! - (to_value) Convert a Rust type into a [`Value`] via Serde serializer.
//!
//! =[ Errors ]
//!
//! [`Error::Syntax`] is text that is not cotomet (or holds what stands for a value not yet
//! known: `$expr`, `<$type>`, `<?...>`), with a line and column.
//! [`Error::Data`] is a value that does not fit the Rust type, with the path
//! from the document root to that value, written the way the document spells
//! it: `bookmarks[1].path: invalid type: integer `1`, expected a string`. A
//! key that is not a bare identifier is quoted (`"a/b"[1]`), and so is one that holds a
//! `.` so it is not read as two steps (`"a.tmt".source`, `"1.0".source`). An enum
//! variant is a key (`effect.Blur`). A `missing field` error is at the map
//! that lacks the field. There is no line or column on a data error, because a
//! [`Value`] carries no positions.

pub mod de;
pub mod error;
pub mod ser;

pub use cotomet_print::{
    MultilineComma, PrintOptions, TupleLayout, TupleLayoutMode, print_scope,
    print_scope_with_options, print_value, print_value_with_options,
};
pub use de::{from_member, from_scope, from_value};
pub use error::{Error, Result, Segment};
pub use ser::to_value;
pub use tomet_ast::cotomet::{Bindings, Member, Scope, Value};

/// Parse a cotomet data document or standalone value into `T` via Serde.
///
/// Accepts `.ctmt` files with optional leading `::declaration` headers,
/// `name { ... }` scopes, and bare dotted keys (ignoring any leading header
/// declarations), as well as standalone cotomet values. Use
/// [`from_str_with_header`] to inspect the leading declarations too.
pub fn from_str<T: for<'de> serde::Deserialize<'de>>(src: &str) -> Result<T> {
    let file = tomet_ast_parser::parse_cotomet_document_or_value(src)?;
    de::from_member(file.body)
}

/// Parse a cotomet data document or standalone value into its leading
/// `::declaration` headers and deserialized body `T` via Serde.
pub fn from_str_with_header<T: for<'de> serde::Deserialize<'de>>(
    src: &str,
) -> Result<(Vec<tomet_ast::Attribute>, T)> {
    let file = tomet_ast_parser::parse_cotomet_document_or_value(src)?;
    let value = de::from_member(file.body)?;
    Ok((file.header, value))
}

/// Render `T` into cotomet data text via Serde.
///
/// Since Serde's data model does not distinguish open [`Scope`]s from closed map tuples,
/// a root keyed-only map (and its non-empty nested maps) is projected into [`Scope`] blocks
/// for idiomatic `.ctmt` output, while empty maps stay `key: ()` and sequences/scalars stay inline.
pub fn to_string<T: serde::Serialize + ?Sized>(value: &T) -> Result<String> {
    to_string_with_options(value, &PrintOptions::default())
}

/// Render `T` into cotomet data text via Serde using `options`.
pub fn to_string_with_options<T: serde::Serialize + ?Sized>(
    value: &T,
    options: &PrintOptions,
) -> Result<String> {
    let v = ser::to_value(value)?;
    match v {
        Value::Tuple(tuple) if tuple.has_no_items() => {
            Ok(cotomet_print::print_scope_with_options(
                &tuple_to_scope(tuple),
                options,
            ))
        }
        other => Ok(cotomet_print::print_value_with_options(&other, 0, options)),
    }
}

fn tuple_to_scope(tuple: tomet_ast::cotomet::Tuple) -> Scope {
    let entries = tuple
        .into_parts()
        .1
        .into_entries()
        .map(|(k, m)| {
            let member = match m {
                Member::Scope(s) => Member::Scope(s),
                Member::Value(Value::Tuple(t)) if !t.is_empty() && t.has_no_items() => {
                    Member::Scope(tuple_to_scope(t))
                }
                Member::Value(v) => Member::Value(v),
            };
            (k, member)
        });
    Scope::from_entries(entries)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde::{Deserialize, Serialize};
    use tomet_scalar::Scalar;

    #[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
    struct Settings {
        style: Option<String>,
        status_bar_visible: Option<bool>,
        refresh_ms: Option<u32>,
        font_size: Option<f64>,
        bookmarks: Vec<Bookmark>,
    }

    #[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
    struct Bookmark {
        label: String,
        path: String,
    }

    #[test]
    fn round_trips_a_struct() {
        let settings = Settings {
            style: Some("Fusion".into()),
            status_bar_visible: Some(true),
            refresh_ms: Some(500),
            font_size: Some(10.5),
            bookmarks: vec![
                Bookmark {
                    label: "Inbox".into(),
                    path: "notes/inbox".into(),
                },
                Bookmark {
                    label: "日誌".into(),
                    path: "notes/journal".into(),
                },
            ],
        };

        let text = to_string(&settings).unwrap();
        let round_tripped: Settings = from_str(&text).unwrap();
        assert_eq!(round_tripped, settings);
    }

    #[test]
    fn a_float_key_is_written_as_the_float_is_written() {
        struct FloatKeyed(f64);
        impl Serialize for FloatKeyed {
            fn serialize<S: serde::Serializer>(
                &self,
                s: S,
            ) -> std::result::Result<S::Ok, S::Error> {
                use serde::ser::SerializeMap;
                let mut map = s.serialize_map(Some(1))?;
                map.serialize_entry(&self.0, &1)?;
                map.end()
            }
        }
        let text = to_string(&FloatKeyed(1.0)).unwrap();
        assert_eq!(text.trim(), "1.0: 1");
        assert_eq!(
            from_str::<std::collections::BTreeMap<String, i32>>(&text).unwrap(),
            std::collections::BTreeMap::from([("1.0".into(), 1)])
        );

        let text_15 = to_string(&FloatKeyed(1.5)).unwrap();
        assert_eq!(text_15.trim(), "1.5: 1");
        assert_eq!(
            from_str::<std::collections::BTreeMap<String, i32>>(&text_15).unwrap(),
            std::collections::BTreeMap::from([("1.5".into(), 1)])
        );
    }

    #[test]
    fn missing_optional_fields_deserialize_to_none() {
        #[derive(Debug, PartialEq, Serialize, Deserialize)]
        struct Small {
            a: Option<String>,
            b: i32,
        }
        let parsed: Small = from_str("b: 7").unwrap();
        assert_eq!(parsed, Small { a: None, b: 7 });
    }

    #[test]
    fn enum_round_trips_as_unit_or_newtype() {
        #[derive(Debug, PartialEq, Serialize, Deserialize)]
        enum Effect {
            None,
            Blur(u32),
        }
        #[derive(Debug, PartialEq, Serialize, Deserialize)]
        struct Wrapper {
            effect: Effect,
        }

        let a = Wrapper {
            effect: Effect::None,
        };
        let b = Wrapper {
            effect: Effect::Blur(4),
        };
        assert_eq!(from_str::<Wrapper>(&to_string(&a).unwrap()).unwrap(), a);
        assert_eq!(from_str::<Wrapper>(&to_string(&b).unwrap()).unwrap(), b);
    }

    #[test]
    fn call_syntax_has_no_serde_equivalent() {
        let err = de::from_value::<i32>(Value::Constructor(
            "enum".into(),
            tomet_ast::cotomet::Tuple::from_unnamed(vec![Value::Scalar(Scalar::Text(
                "card".into(),
            ))]),
        ))
        .unwrap_err();
        let msg = err.to_string();
        assert!(msg.contains("call syntax"), "unexpected message: {msg}");
    }

    #[test]
    fn deserialize_seq_and_tuple_take_unnamed_entries() {
        use tomet_ast::cotomet::{Member, Tuple};
        let mixed = Value::Tuple(
            Tuple::try_from_parts(
                [Value::Scalar(Scalar::Int(10)), Value::Scalar(Scalar::Int(20))],
                [(
                    "a".to_string(),
                    Member::Value(Value::Scalar(Scalar::Text("x".into()))),
                )],
            )
            .unwrap(),
        );
        let seq: Vec<i64> = from_value(mixed.clone()).expect("seq takes unnamed entries");
        assert_eq!(seq, vec![10, 20]);
        let pair: (i64, i64) = from_value(mixed).expect("tuple takes unnamed entries");
        assert_eq!(pair, (10, 20));
    }

    #[test]
    fn deserialize_map_takes_named_entries_and_struct_binds_positional_and_named() {
        use std::collections::BTreeMap;
        use tomet_ast::cotomet::{Member, Tuple};

        let mixed_for_map = Value::Tuple(
            Tuple::try_from_parts(
                [Value::Scalar(Scalar::Int(10))],
                [
                    (
                        "label".to_string(),
                        Member::Value(Value::Scalar(Scalar::Text("Inbox".into()))),
                    ),
                    (
                        "path".to_string(),
                        Member::Value(Value::Scalar(Scalar::Text("notes/inbox".into()))),
                    ),
                ],
            )
            .unwrap(),
        );
        let map: BTreeMap<String, String> =
            from_value(mixed_for_map.clone()).expect("map takes named entries");
        assert_eq!(map.len(), 2);
        assert_eq!(map.get("label").map(String::as_str), Some("Inbox"));
        assert_eq!(map.get("path").map(String::as_str), Some("notes/inbox"));

        // For a struct, positional entry 0 binds `label`, so also naming `label` is a duplicate.
        let err = from_value::<Bookmark>(mixed_for_map)
            .unwrap_err()
            .to_string();
        assert!(err.contains("duplicate field `label`"), "{err}");

        let mixed_for_struct = Value::Tuple(
            Tuple::try_from_parts(
                [Value::Scalar(Scalar::Text("Inbox".into()))],
                [(
                    "path".to_string(),
                    Member::Value(Value::Scalar(Scalar::Text("notes/inbox".into()))),
                )],
            )
            .unwrap(),
        );
        let bm: Bookmark = from_value(mixed_for_struct).expect("struct binds positional + named");
        assert_eq!(
            bm,
            Bookmark {
                label: "Inbox".into(),
                path: "notes/inbox".into(),
            }
        );
    }

    #[test]
    fn empty_tuple_deserializes_into_vec_and_into_map() {
        use std::collections::BTreeMap;
        use tomet_ast::cotomet::Tuple;
        let empty = Value::Tuple(Tuple::new());
        let vec: Vec<i32> = from_value(empty.clone()).expect("empty tuple into Vec");
        assert!(vec.is_empty());
        let map: BTreeMap<String, i32> = from_value(empty).expect("empty tuple into map");
        assert!(map.is_empty());
        assert!(from_str::<Vec<i32>>("()").unwrap().is_empty());
        assert!(from_str::<Vec<i32>>("{}").is_err());
        assert!(from_str::<BTreeMap<String, i32>>("()").unwrap().is_empty());
        assert!(from_str::<BTreeMap<String, i32>>("{}").is_err());
    }

    #[test]
    fn deserialize_any_dispatches_by_shape() {
        use tomet_ast::cotomet::{Member, Tuple};

        #[derive(Debug, PartialEq)]
        enum AnyShape {
            Seq(Vec<i64>),
            Map(Vec<(String, String)>),
        }

        impl<'de> Deserialize<'de> for AnyShape {
            fn deserialize<D: serde::Deserializer<'de>>(
                deserializer: D,
            ) -> std::result::Result<Self, D::Error> {
                struct AnyVisitor;
                impl<'de> serde::de::Visitor<'de> for AnyVisitor {
                    type Value = AnyShape;
                    fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                        write!(f, "seq or map")
                    }
                    fn visit_seq<A: serde::de::SeqAccess<'de>>(
                        self,
                        mut seq: A,
                    ) -> std::result::Result<Self::Value, A::Error> {
                        let mut v = Vec::new();
                        while let Some(item) = seq.next_element()? {
                            v.push(item);
                        }
                        Ok(AnyShape::Seq(v))
                    }
                    fn visit_map<A: serde::de::MapAccess<'de>>(
                        self,
                        mut map: A,
                    ) -> std::result::Result<Self::Value, A::Error> {
                        let mut v = Vec::new();
                        while let Some((k, val)) = map.next_entry()? {
                            v.push((k, val));
                        }
                        Ok(AnyShape::Map(v))
                    }
                }
                deserializer.deserialize_any(AnyVisitor)
            }
        }

        // Empty -> empty map
        assert_eq!(
            from_value::<AnyShape>(Value::Tuple(Tuple::new())).unwrap(),
            AnyShape::Map(vec![])
        );
        // Unnamed only -> seq
        assert_eq!(
            from_value::<AnyShape>(Value::Tuple(Tuple::from_unnamed(vec![
                Value::Scalar(Scalar::Int(1)),
                Value::Scalar(Scalar::Int(2)),
            ])))
            .unwrap(),
            AnyShape::Seq(vec![1, 2])
        );
        // Named only -> map
        assert_eq!(
            from_value::<AnyShape>(Value::Tuple(Tuple::from_named(vec![(
                "k".into(),
                Value::Scalar(Scalar::Text("v".into())),
            )])))
            .unwrap(),
            AnyShape::Map(vec![("k".into(), "v".into())])
        );
        // Mixed -> map with unnamed items keyed by position first, then keyed bindings
        assert_eq!(
            from_value::<AnyShape>(Value::Tuple(
                Tuple::try_from_parts(
                    [
                        Value::Scalar(Scalar::Text("a".into())),
                        Value::Scalar(Scalar::Text("b".into())),
                    ],
                    [(
                        "k".to_string(),
                        Member::Value(Value::Scalar(Scalar::Text("v".into()))),
                    )],
                )
                .unwrap()
            ))
            .unwrap(),
            AnyShape::Map(vec![
                ("0".into(), "a".into()),
                ("1".into(), "b".into()),
                ("k".into(), "v".into()),
            ])
        );
    }

    #[test]
    fn mixed_tuple_from_source_deserializes() {
        use std::collections::BTreeMap;
        let map: BTreeMap<String, String> =
            from_str(r#"(a, sep: ",")"#).expect("reads mixed tuple from source into map");
        assert_eq!(map, BTreeMap::from([("sep".into(), ",".into())]));

        let seq: Vec<String> =
            from_str(r#"(a, sep: ",")"#).expect("reads mixed tuple from source into seq");
        assert_eq!(seq, vec!["a"]);
    }

    #[test]
    fn a_map_keyed_by_paths_round_trips_through_serde() {
        use std::collections::BTreeMap;

        let mut managed = BTreeMap::new();
        managed.insert(
            "tmtroot/schema/rust.vocabulary.tmt".to_string(),
            "../v/rust".to_string(),
        );
        managed.insert(
            "tmtroot/schema/writ.vocabulary.tmt".to_string(),
            "../v/writ".to_string(),
        );

        let text = to_string(&managed).unwrap();
        assert!(
            text.contains("\"tmtroot/schema/rust.vocabulary.tmt\": "),
            "{text}"
        );
        assert_eq!(
            from_str::<BTreeMap<String, String>>(&text).unwrap(),
            managed
        );
    }

    #[test]
    fn a_float_field_keeps_its_float_spelling_through_serde() {
        #[derive(Debug, PartialEq, Serialize, Deserialize)]
        struct Sample {
            x: f64,
            n: i64,
        }
        let sample = Sample { x: 1.0, n: 1 };
        let text = to_string(&sample).unwrap();
        assert_eq!(text, "x: 1.0\nn: 1");
        assert_eq!(from_str::<Sample>(&text).unwrap(), sample);
        // an int widens to a float field, as in serde_json
        assert_eq!(from_str::<f64>("1").unwrap(), 1.0);
    }

    #[test]
    fn an_unsigned_integer_beyond_i64_is_kept_as_its_digits_not_wrapped() {
        assert_eq!(to_string(&(i64::MAX as u64)).unwrap(), i64::MAX.to_string());
        assert_eq!(to_string(&u64::MAX).unwrap(), u64::MAX.to_string());
        assert_eq!(from_str::<u64>(&u64::MAX.to_string()).unwrap(), u64::MAX);
        assert_eq!(to_string(&u128::MAX).unwrap(), u128::MAX.to_string());
        assert_eq!(from_str::<u128>(&u128::MAX.to_string()).unwrap(), u128::MAX);
    }

    #[test]
    fn a_string_target_takes_a_bare_scalar_as_the_text_it_was_written_as() {
        // the revision that needs no quotes: `rev: 1.10` is not read as 1.1
        #[derive(Debug, PartialEq, serde::Deserialize)]
        struct Rev {
            rev: String,
        }
        for (src, want) in [
            ("rev: 1.10", "1.10"),
            ("rev: 1.0", "1.0"),
            ("rev: 1e3", "1e3"),
            ("rev: 2024", "2024"),
            ("rev: true", "true"),
            ("rev: 1.10.0", "1.10.0"),
            ("rev: \"1.10\"", "1.10"),
        ] {
            assert_eq!(from_str::<Rev>(src).unwrap().rev, want, "{src}");
        }
        // a float target still reads the number
        assert_eq!(from_str::<f64>("1.10").unwrap(), 1.1);
        assert_eq!(from_str::<i64>("-0").unwrap(), 0);
    }

    #[test]
    fn a_list_reads_into_a_vec() {
        assert_eq!(from_str::<Vec<i32>>("(1, 2, 3)").unwrap(), vec![1, 2, 3]);
    }

    #[test]
    fn a_list_call_is_not_a_sequence() {
        let err = failure::<Vec<i32>>("list(1, 2)");
        assert!(err.contains("call syntax `list(...)`"), "{err}");
    }

    #[test]
    fn an_empty_document_fills_every_optional_field() {
        let all_optional: std::collections::BTreeMap<String, i32> = from_str("").unwrap();
        assert!(all_optional.is_empty());
        #[derive(Debug, PartialEq, Deserialize)]
        struct Opt {
            a: Option<i32>,
        }
        assert_eq!(from_str::<Opt>("// nothing\n").unwrap(), Opt { a: None });
    }

    fn failure<T: for<'de> Deserialize<'de> + std::fmt::Debug>(src: &str) -> String {
        from_str::<T>(src).unwrap_err().to_string()
    }

    #[test]
    fn a_data_error_names_the_key_path_to_the_value() {
        let err = failure::<Settings>("bookmarks: ((label: a, path: (1)))");
        assert!(err.starts_with("bookmarks[0].path: "), "{err}");
        assert!(err.contains("invalid type"), "{err}");

        let err = failure::<Settings>("refresh_ms: x\nbookmarks: ()");
        assert!(err.starts_with("refresh_ms: "), "{err}");
    }

    #[test]
    fn a_missing_field_is_reported_at_the_map_that_lacks_it() {
        let err = failure::<Settings>("bookmarks: ((label: a, path: p), (label: b))");
        assert!(err.starts_with("bookmarks[1]: "), "{err}");
        assert!(err.contains("missing field `path`"), "{err}");

        // at the top level there is no path to name
        let err = failure::<Settings>("style: x");
        assert!(err.starts_with("missing field"), "{err}");
    }

    #[test]
    fn a_key_that_needs_quotes_is_quoted_in_the_path() {
        use std::collections::BTreeMap;
        let err = failure::<BTreeMap<String, Vec<i32>>>(r#""a/b": (1, x)"#);
        assert!(err.starts_with("\"a/b\"[1]: "), "{err}");
    }

    #[test]
    fn a_key_holding_a_dot_is_quoted_so_it_is_not_taken_for_two_steps() {
        use std::collections::BTreeMap;
        // Quoted `"a.tmt"` is a single literal key; in an error path it is quoted too
        let err = failure::<BTreeMap<String, Bookmark>>(r#""a.tmt": (label: x)"#);
        assert!(err.starts_with("\"a.tmt\": "), "{err}");
        assert!(err.contains("missing field `path`"), "{err}");

        let err = failure::<BTreeMap<String, Bookmark>>(r#""a.tmt": (label: x, path: (1))"#);
        assert!(err.starts_with("\"a.tmt\".path: "), "{err}");

        // Bare `a.tmt` expands into two nested steps `a` -> `tmt`
        let err =
            failure::<BTreeMap<String, BTreeMap<String, Bookmark>>>("a.tmt: (label: x, path: (1))");
        assert!(err.starts_with("a.tmt.path: "), "{err}");

        // A numeric key stays bare in source (`1.0: ...`) but is quoted in error paths
        let err = failure::<BTreeMap<String, Bookmark>>("1.0: (label: x, path: (1))");
        assert!(err.starts_with("\"1.0\".path: "), "{err}");

        // A key without a dot stays bare
        let err = failure::<BTreeMap<String, Bookmark>>("a-b: (label: x, path: (1))");
        assert!(err.starts_with("a-b.path: "), "{err}");
    }

    #[test]
    fn scopes_and_dotted_keys_deserialize_equivalently() {
        #[derive(Debug, PartialEq, Deserialize)]
        struct UiConfig {
            markers: MarkersConfig,
        }
        #[derive(Debug, PartialEq, Deserialize)]
        struct MarkersConfig {
            enable: bool,
        }
        #[derive(Debug, PartialEq, Deserialize)]
        struct Doc {
            ui: UiConfig,
        }

        let want = Doc {
            ui: UiConfig {
                markers: MarkersConfig { enable: true },
            },
        };

        for src in [
            "ui.markers.enable: true\n",
            "ui.markers {\n  enable: true\n}\n",
            "ui {\n  markers {\n    enable: true\n  }\n}\n",
            "ui {\n  markers.enable: true\n}\n",
        ] {
            assert_eq!(from_str::<Doc>(src).unwrap(), want, "{src:?}");
        }
    }

    #[test]
    fn reopened_and_merged_scopes_deserialize() {
        #[derive(Debug, PartialEq, Deserialize)]
        struct Book {
            title: String,
            lang: String,
        }
        #[derive(Debug, PartialEq, Deserialize)]
        struct Markers {
            enable: bool,
            strikethrough: bool,
        }
        #[derive(Debug, PartialEq, Deserialize)]
        struct Ui {
            markers: Markers,
            hero_chips: Vec<String>,
        }
        #[derive(Debug, PartialEq, Deserialize)]
        struct Config {
            book: Book,
            ui: Ui,
        }

        let src = r#"
book {
  title: "tomet-shelf docs"
}

ui {
  markers {
    enable: true
  }
}

book {
  lang: en
}

ui.markers {
  strikethrough: false
}

ui.hero_chips: (status, updated)
"#;

        let parsed: Config = from_str(src).unwrap();
        assert_eq!(
            parsed,
            Config {
                book: Book {
                    title: "tomet-shelf docs".into(),
                    lang: "en".into(),
                },
                ui: Ui {
                    markers: Markers {
                        enable: true,
                        strikethrough: false,
                    },
                    hero_chips: vec!["status".into(), "updated".into()],
                },
            }
        );
    }

    #[test]
    fn round_trips_literal_dotted_keys_in_maps() {
        use std::collections::BTreeMap;

        let mut map = BTreeMap::new();
        map.insert("a.tmt".to_string(), "one".to_string());
        map.insert("ui.markers.enable".to_string(), "two".to_string());
        map.insert("a.1".to_string(), "three".to_string());
        map.insert("true.a".to_string(), "four".to_string());
        map.insert("1.0".to_string(), "five".to_string());
        map.insert("plain".to_string(), "six".to_string());

        let text = to_string(&map).unwrap();
        assert!(text.contains("\"a.tmt\": one"), "{text}");
        assert!(text.contains("\"ui.markers.enable\": two"), "{text}");
        assert!(text.contains("\"a.1\": three"), "{text}");
        assert!(text.contains("\"true.a\": four"), "{text}");
        assert!(text.contains("1.0: five"), "{text}");
        assert!(text.contains("plain: six"), "{text}");

        let round_tripped: BTreeMap<String, String> = from_str(&text).unwrap();
        assert_eq!(round_tripped, map);

        // Nested non-empty maps in scope position render as `Scope {}` blocks and quote
        // literal dotted scope heads (`"outer.key" { ... }`) and keys.
        let mut nested = BTreeMap::new();
        nested.insert("outer.key".to_string(), map.clone());
        let nested_text = to_string(&nested).unwrap();
        assert!(
            nested_text.starts_with("\"outer.key\" {\n  "),
            "{nested_text}"
        );
        assert!(nested_text.contains("  \"a.tmt\": one"), "{nested_text}");
        let round_tripped_nested: BTreeMap<String, BTreeMap<String, String>> =
            from_str(&nested_text).unwrap();
        assert_eq!(round_tripped_nested, nested);

        // Nested maps inside parentheses also quote literal dotted keys.
        let in_list = vec![map];
        let list_text = to_string(&in_list).unwrap();
        assert!(list_text.contains("\"a.tmt\": one"), "{list_text}");
        assert!(list_text.starts_with("(\n  ("), "{list_text}");
        assert_eq!(
            from_str::<Vec<BTreeMap<String, String>>>(&list_text).unwrap(),
            in_list
        );
        let compact_list = to_string_with_options(&in_list, &PrintOptions::compact()).unwrap();
        assert!(compact_list.starts_with("(("), "{compact_list}");
        assert_eq!(
            from_str::<Vec<BTreeMap<String, String>>>(&compact_list).unwrap(),
            in_list
        );
    }

    #[test]
    fn deserializes_shelf_ctmt_shaped_nested_config() {
        use std::collections::BTreeMap;

        #[derive(Debug, PartialEq, Serialize, Deserialize)]
        struct ShelfConfig {
            book: BookConfig,
            build: BuildConfig,
            ui: UiConfig,
        }

        #[derive(Debug, PartialEq, Serialize, Deserialize)]
        struct BookConfig {
            title: String,
            lang: String,
            dest: String,
        }

        #[derive(Debug, PartialEq, Serialize, Deserialize)]
        struct BuildConfig {
            base: String,
            kinds: Vec<String>,
            routing: String,
        }

        #[derive(Debug, PartialEq, Serialize, Deserialize)]
        struct UiConfig {
            markers: MarkersConfig,
            hero_chips: Vec<HeroChip>,
        }

        #[derive(Debug, PartialEq, Serialize, Deserialize)]
        struct MarkersConfig {
            enable: bool,
            strikethrough: bool,
            custom: BTreeMap<String, CustomMarker>,
        }

        #[derive(Debug, PartialEq, Serialize, Deserialize)]
        struct CustomMarker {
            icon: String,
            color: String,
        }

        #[derive(Debug, PartialEq, Serialize, Deserialize)]
        struct HeroChip {
            field: String,
            label: Option<String>,
            format: Option<String>,
        }

        let src = r##"
book {
  title: "tomet-shelf docs"
  lang:  en
  dest:  dist
}

build {
  base:    "/tomet-shelf"
  kinds:   ("*", "!config", "!blueprint", "!vocabulary")
  routing: id
}

ui.markers {
  enable:        true
  strikethrough: true
  custom: (
    fire: (icon: flame, color: "#f97316")
  )
}

ui.hero_chips: (
  (field: status, label: "Status")
  (field: updated, format: "YYYY-MM-DD")
  (field: author, label: "Author")
)
"##;

        let parsed: ShelfConfig = from_str(src).unwrap();
        let expected = ShelfConfig {
            book: BookConfig {
                title: "tomet-shelf docs".into(),
                lang: "en".into(),
                dest: "dist".into(),
            },
            build: BuildConfig {
                base: "/tomet-shelf".into(),
                kinds: vec![
                    "*".into(),
                    "!config".into(),
                    "!blueprint".into(),
                    "!vocabulary".into(),
                ],
                routing: "id".into(),
            },
            ui: UiConfig {
                markers: MarkersConfig {
                    enable: true,
                    strikethrough: true,
                    custom: BTreeMap::from([(
                        "fire".into(),
                        CustomMarker {
                            icon: "flame".into(),
                            color: "#f97316".into(),
                        },
                    )]),
                },
                hero_chips: vec![
                    HeroChip {
                        field: "status".into(),
                        label: Some("Status".into()),
                        format: None,
                    },
                    HeroChip {
                        field: "updated".into(),
                        label: None,
                        format: Some("YYYY-MM-DD".into()),
                    },
                    HeroChip {
                        field: "author".into(),
                        label: Some("Author".into()),
                        format: None,
                    },
                ],
            },
        };
        assert_eq!(parsed, expected);

        let printed = to_string(&parsed).unwrap();
        assert_eq!(
            printed,
            "\
book {
  title: \"tomet-shelf docs\"
  lang: en
  dest: dist
}
build {
  base: /tomet-shelf
  kinds: (\"*\", \"!config\", \"!blueprint\", \"!vocabulary\")
  routing: id
}
ui {
  markers {
    enable: true
    strikethrough: true
    custom {
      fire {
        icon: flame
        color: #f97316
      }
    }
  }
  hero_chips: (
    (field: status, label: Status, format: none)
    (field: updated, label: none, format: YYYY-MM-DD)
    (field: author, label: Author, format: none)
  )
}"
        );
        let round_tripped: ShelfConfig = from_str(&printed).unwrap();
        assert_eq!(round_tripped, expected);
    }

    #[test]
    fn an_enum_variant_is_part_of_the_path() {
        #[derive(Debug, Deserialize)]
        #[allow(dead_code)]
        enum Effect {
            Blur(u32),
        }
        #[derive(Debug, Deserialize)]
        #[allow(dead_code)]
        struct Wrapper {
            effect: Effect,
        }
        let err = failure::<Wrapper>("effect: Blur(big)");
        assert!(err.starts_with("effect.Blur: "), "{err}");
    }

    #[test]
    fn the_path_is_data_not_just_text() {
        let Error::Data { path, .. } =
            from_str::<Settings>("bookmarks: ((label: a, path: (1)))").unwrap_err()
        else {
            panic!("expected a data error");
        };
        assert_eq!(
            path,
            [
                Segment::Key("bookmarks".into()),
                Segment::Index(0),
                Segment::Key("path".into())
            ]
        );
    }

    #[test]
    fn a_syntax_error_keeps_its_position_and_has_no_path() {
        let err = from_str::<Settings>("a: 1\nb: \"x").unwrap_err();
        assert!(matches!(err, Error::Syntax(ref e) if e.line == 2), "{err}");
    }

    #[test]
    fn enum_round_trips_all_four_variant_kinds() {
        #[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
        enum Shape {
            Point,
            Radius(u32),
            Rgb(u8, u8, u8),
            Icon { icon: String, color: String },
            Pair((i32, i32)),
            Boxed(Bookmark),
            EmptyTuple(),
            EmptyStruct {},
        }

        #[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
        struct Holder {
            shape: Shape,
        }

        let cases = [
            (Shape::Point, "Point"),
            (Shape::Radius(5), "Radius(5)"),
            (Shape::Rgb(255, 128, 0), "Rgb(255, 128, 0)"),
            (
                Shape::Icon {
                    icon: "flame".into(),
                    color: "#f97316".into(),
                },
                "Icon(icon: flame, color: #f97316)",
            ),
            (Shape::Pair((1, 2)), "Pair((1, 2))"),
            (
                Shape::Boxed(Bookmark {
                    label: "Inbox".into(),
                    path: "notes/inbox".into(),
                }),
                "Boxed((label: Inbox, path: notes/inbox))",
            ),
            (Shape::EmptyTuple(), "EmptyTuple()"),
            (Shape::EmptyStruct {}, "EmptyStruct()"),
        ];

        for (variant, expected_text) in cases {
            let text = to_string(&variant).unwrap();
            assert_eq!(text, expected_text);
            assert_eq!(from_str::<Shape>(&text).unwrap(), variant);

            let wrapped = Holder {
                shape: variant.clone(),
            };
            let wrapped_text = to_string(&wrapped).unwrap();
            assert_eq!(wrapped_text, format!("shape: {expected_text}"));
            assert_eq!(from_str::<Holder>(&wrapped_text).unwrap(), wrapped);
        }

        // Empty-arg Call `Point()` also deserializes to the unit variant `Shape::Point`.
        assert_eq!(from_str::<Shape>("Point()").unwrap(), Shape::Point);
    }

    #[test]
    fn struct_deserializes_from_positional_mixed_and_named_tuples() {
        #[derive(Debug, PartialEq, Deserialize)]
        struct HeroChip {
            field: String,
            label: Option<String>,
            format: Option<String>,
        }

        #[derive(Debug, PartialEq, Deserialize)]
        struct Wrapper {
            chips: Vec<HeroChip>,
        }

        let src = r#"
chips: (
  (status, label: "Status")
  (updated, format: "YYYY-MM-DD")
  (author, "Author", "plain")
  (field: tags, label: "Tags")
)
"#;
        let parsed: Wrapper = from_str(src).unwrap();
        assert_eq!(
            parsed.chips,
            vec![
                HeroChip {
                    field: "status".into(),
                    label: Some("Status".into()),
                    format: None,
                },
                HeroChip {
                    field: "updated".into(),
                    label: None,
                    format: Some("YYYY-MM-DD".into()),
                },
                HeroChip {
                    field: "author".into(),
                    label: Some("Author".into()),
                    format: Some("plain".into()),
                },
                HeroChip {
                    field: "tags".into(),
                    label: Some("Tags".into()),
                    format: None,
                },
            ]
        );

        // Standalone mixed tuple at top level (with or without outer parens).
        assert_eq!(
            from_str::<HeroChip>("(status, label: \"Status\")").unwrap(),
            HeroChip {
                field: "status".into(),
                label: Some("Status".into()),
                format: None,
            }
        );
        assert_eq!(
            from_str::<HeroChip>("status, label: \"Status\"").unwrap(),
            HeroChip {
                field: "status".into(),
                label: Some("Status".into()),
                format: None,
            }
        );
    }

    #[test]
    fn struct_variant_supports_positional_and_named_args() {
        #[derive(Debug, PartialEq, Deserialize)]
        enum Marker {
            Icon {
                icon: String,
                color: String,
                size: Option<u32>,
            },
        }

        assert_eq!(
            from_str::<Marker>(r##"Icon(flame, color: "#f97316")"##).unwrap(),
            Marker::Icon {
                icon: "flame".into(),
                color: "#f97316".into(),
                size: None,
            }
        );
        assert_eq!(
            from_str::<Marker>(r##"Icon(flame, "#f97316", 16)"##).unwrap(),
            Marker::Icon {
                icon: "flame".into(),
                color: "#f97316".into(),
                size: Some(16),
            }
        );
        assert_eq!(
            from_str::<Marker>(r##"Icon(icon: flame, color: "#f97316")"##).unwrap(),
            Marker::Icon {
                icon: "flame".into(),
                color: "#f97316".into(),
                size: None,
            }
        );
    }

    #[test]
    fn struct_and_enum_error_cases() {
        #[derive(Debug, Deserialize)]
        #[allow(dead_code)]
        struct Pair {
            first: u32,
            second: String,
        }

        #[derive(Debug, Deserialize)]
        #[allow(dead_code)]
        enum Effect {
            Unit,
            Blur(u32),
            Rgb(u8, u8, u8),
            Icon { icon: String, color: String },
        }

        #[derive(Debug, Deserialize)]
        #[allow(dead_code)]
        struct Boxed {
            pair: Option<Pair>,
            effect: Option<Effect>,
        }

        // Excess positional arguments on struct and struct variant.
        let err = failure::<Pair>("(1, two, three)");
        assert!(
            err.contains("too many positional fields: expected at most 2, got 3"),
            "{err}"
        );
        let err = failure::<Boxed>(r##"effect: Icon(flame, "#fff", extra)"##);
        assert!(err.starts_with("effect.Icon: "), "{err}");
        assert!(
            err.contains("too many positional fields: expected at most 2, got 3"),
            "{err}"
        );

        // Positional vs named duplicate field on struct and struct variant.
        let err = failure::<Pair>("(1, first: 2, second: ok)");
        assert!(
            err.contains("duplicate field `first`: already set by positional argument"),
            "{err}"
        );
        let err = failure::<Boxed>(r##"effect: Icon(flame, icon: bolt, color: "#fff")"##);
        assert!(err.starts_with("effect.Icon: "), "{err}");
        assert!(
            err.contains("duplicate field `icon`: already set by positional argument"),
            "{err}"
        );

        // Old `(Variant: payload)` syntax is completely rejected for enums.
        let err = failure::<Effect>("(Blur: 5)");
        assert!(
            err.contains("expected a variant name or call `Variant(...)`"),
            "{err}"
        );
        let err = failure::<Boxed>("effect: (Blur: big)");
        assert!(err.starts_with("effect: "), "{err}");
        assert!(
            err.contains("expected a variant name or call `Variant(...)`"),
            "{err}"
        );

        // Named argument in tuple variant is rejected.
        let err = failure::<Boxed>("effect: Rgb(255, g: 128, b: 0)");
        assert!(err.starts_with("effect.Rgb: "), "{err}");
        assert!(
            err.contains("expected positional arguments for tuple variant, got named argument `g`"),
            "{err}"
        );
        let err = failure::<Effect>("Rgb(r: 255, g: 128, b: 0)");
        assert!(err.starts_with("Rgb: "), "{err}");

        // Unit variant with arguments is rejected.
        let err = failure::<Boxed>("effect: Unit(1)");
        assert!(err.starts_with("effect.Unit: "), "{err}");
        assert!(
            err.contains("expected no arguments for unit variant, got 1 arg(s)"),
            "{err}"
        );

        // Newtype variant requires exactly 1 positional argument.
        let err = failure::<Boxed>("effect: Blur()");
        assert!(err.starts_with("effect.Blur: "), "{err}");
        assert!(err.contains("expected 1 positional argument"), "{err}");
        let err = failure::<Boxed>("effect: Blur(1, 2)");
        assert!(err.starts_with("effect.Blur: "), "{err}");
        assert!(err.contains("expected 1 positional argument"), "{err}");
        let err = failure::<Boxed>("effect: Blur(radius: 5)");
        assert!(err.starts_with("effect.Blur: "), "{err}");
        assert!(err.contains("named argument"), "{err}");

        // Error path preserves field name for positional field, index for tuple variant, field for struct variant.
        let err = failure::<Boxed>("pair: (not_a_num, ok)");
        assert!(err.starts_with("pair.first: "), "{err}");
        let err = failure::<Boxed>("effect: Rgb(255, bad, 0)");
        assert!(err.starts_with("effect.Rgb[1]: "), "{err}");
        let err = failure::<Boxed>("effect: Icon(flame, color: (1))");
        assert!(err.starts_with("effect.Icon.color: "), "{err}");

        // What stands for a value not yet known is rejected as a syntax error.
        for non_data in ["pair: $macro.x()", "pair: <$int>", "pair: <?matcher>"] {
            assert!(
                matches!(from_str::<Boxed>(non_data), Err(Error::Syntax(_))),
                "{non_data}"
            );
        }
    }

    #[test]
    fn content_reads_as_the_tomet_text_it_holds() {
        #[derive(Debug, serde::Deserialize, PartialEq)]
        struct Page {
            title: String,
            note: String,
        }
        let page: Page =
            from_str("title: T\nnote: | one `[x]` | y\n      | two\n      |\n      | three\n")
                .unwrap();
        assert_eq!(page.note, "one `[x]` | y\ntwo\n\nthree");
        let bracketed: Page =
            from_str("title: T\nnote: [ one `[x]` | y\n  two\n\n  three ]\n").unwrap();
        assert_eq!(bracketed, page);
    }

    #[test]
    fn from_str_and_from_str_with_header_handle_declarations() {
        #[derive(Debug, PartialEq, Deserialize)]
        struct Doc {
            title: String,
        }

        let src = r#"
::kind(shelf, version: "0.1.0")
::use(base)

title: "My Shelf"
"#;
        assert_eq!(
            from_str::<Doc>(src).unwrap(),
            Doc {
                title: "My Shelf".into()
            }
        );

        let (header, doc) = from_str_with_header::<Doc>(src).unwrap();
        assert_eq!(
            doc,
            Doc {
                title: "My Shelf".into()
            }
        );
        assert_eq!(header.len(), 2);
        assert_eq!(header[0].name.name, "kind");
        let kind_args = header[0].args.as_ref().unwrap();
        assert_eq!(
            kind_args.nth_unnamed(0),
            Some(&tomet_ast::Value::Scalar(Scalar::Text("shelf".into())))
        );
        assert_eq!(
            kind_args.get("version"),
            Some(&tomet_ast::Value::Scalar(Scalar::Text("0.1.0".into())))
        );
        assert_eq!(header[1].name.name, "use");

        // Header + lone scalar/enum body.
        let (header_scalar, num) = from_str_with_header::<i32>("::kind(num)\n42\n").unwrap();
        assert_eq!(header_scalar.len(), 1);
        assert_eq!(num, 42);

        // Header-only document deserializes empty body.
        #[derive(Debug, PartialEq, Deserialize)]
        struct Opt {
            a: Option<String>,
        }
        let (header_only, opt) = from_str_with_header::<Opt>("::kind(shelf)\n").unwrap();
        assert_eq!(header_only.len(), 1);
        assert_eq!(opt, Opt { a: None });

        // Headerless document returns empty declarations.
        let (empty_header, doc_plain) = from_str_with_header::<Doc>("title: Plain\n").unwrap();
        assert!(empty_header.is_empty());
        assert_eq!(
            doc_plain,
            Doc {
                title: "Plain".into()
            }
        );
    }

    #[test]
    fn deserializes_full_shelf_ctmt_with_header_scopes_mixed_chips_and_call_enums() {
        use std::collections::BTreeMap;

        #[derive(Debug, PartialEq, Serialize, Deserialize)]
        struct ShelfConfig {
            book: BookConfig,
            build: BuildConfig,
            ui: UiConfig,
        }

        #[derive(Debug, PartialEq, Serialize, Deserialize)]
        struct BookConfig {
            title: String,
            lang: String,
            dest: String,
        }

        #[derive(Debug, PartialEq, Serialize, Deserialize)]
        struct BuildConfig {
            base: String,
            kinds: Vec<String>,
            routing: Routing,
        }

        #[derive(Debug, PartialEq, Serialize, Deserialize)]
        enum Routing {
            Id,
            Path,
            Custom(String),
        }

        #[derive(Debug, PartialEq, Serialize, Deserialize)]
        struct UiConfig {
            markers: MarkersConfig,
            hero_chips: Vec<HeroChip>,
        }

        #[derive(Debug, PartialEq, Serialize, Deserialize)]
        struct MarkersConfig {
            enable: bool,
            strikethrough: bool,
            custom: BTreeMap<String, MarkerDef>,
        }

        #[derive(Debug, PartialEq, Serialize, Deserialize)]
        enum MarkerDef {
            Icon { icon: String, color: String },
            Emoji(String),
        }

        #[derive(Debug, PartialEq, Serialize, Deserialize)]
        struct HeroChip {
            field: String,
            label: Option<String>,
            format: Option<String>,
        }

        let src = r##"
::kind(shelf, version: "0.1.0")

book {
  title: "tomet-shelf docs"
  lang:  en
  dest:  dist
}

build {
  base:    "/tomet-shelf"
  kinds:   ("*", "!config", "!blueprint", "!vocabulary")
  routing: Id
}

ui.markers {
  enable:        true
  strikethrough: true
  custom: (
    fire: Icon(flame, color: "#f97316")
    star: Emoji("★")
  )
}

ui.hero_chips: (
  (status, label: "Status")
  (updated, format: "YYYY-MM-DD")
  (author, label: "Author")
)
"##;

        let expected = ShelfConfig {
            book: BookConfig {
                title: "tomet-shelf docs".into(),
                lang: "en".into(),
                dest: "dist".into(),
            },
            build: BuildConfig {
                base: "/tomet-shelf".into(),
                kinds: vec![
                    "*".into(),
                    "!config".into(),
                    "!blueprint".into(),
                    "!vocabulary".into(),
                ],
                routing: Routing::Id,
            },
            ui: UiConfig {
                markers: MarkersConfig {
                    enable: true,
                    strikethrough: true,
                    custom: BTreeMap::from([
                        (
                            "fire".into(),
                            MarkerDef::Icon {
                                icon: "flame".into(),
                                color: "#f97316".into(),
                            },
                        ),
                        ("star".into(), MarkerDef::Emoji("★".into())),
                    ]),
                },
                hero_chips: vec![
                    HeroChip {
                        field: "status".into(),
                        label: Some("Status".into()),
                        format: None,
                    },
                    HeroChip {
                        field: "updated".into(),
                        label: None,
                        format: Some("YYYY-MM-DD".into()),
                    },
                    HeroChip {
                        field: "author".into(),
                        label: Some("Author".into()),
                        format: None,
                    },
                ],
            },
        };

        let (header, parsed) = from_str_with_header::<ShelfConfig>(src).unwrap();
        assert_eq!(header.len(), 1);
        assert_eq!(header[0].name.name, "kind");
        assert_eq!(parsed, expected);
        assert_eq!(from_str::<ShelfConfig>(src).unwrap(), expected);

        let printed = to_string(&parsed).unwrap();
        assert_eq!(
            printed,
            "\
book {
  title: \"tomet-shelf docs\"
  lang: en
  dest: dist
}
build {
  base: /tomet-shelf
  kinds: (\"*\", \"!config\", \"!blueprint\", \"!vocabulary\")
  routing: Id
}
ui {
  markers {
    enable: true
    strikethrough: true
    custom {
      fire: Icon(icon: flame, color: #f97316)
      star: Emoji(★)
    }
  }
  hero_chips: (
    (field: status, label: Status, format: none)
    (field: updated, label: none, format: YYYY-MM-DD)
    (field: author, label: Author, format: none)
  )
}"
        );
        let round_tripped: ShelfConfig = from_str(&printed).unwrap();
        assert_eq!(round_tripped, expected);
    }

    #[test]
    fn print_value_emits_scopes_for_nested_maps_and_keeps_empty_tuples_and_non_identifier_heads() {
        use std::collections::BTreeMap;

        #[derive(Debug, PartialEq, Serialize, Deserialize)]
        struct Book {
            title: String,
            lang: String,
        }

        #[derive(Debug, PartialEq, Serialize, Deserialize)]
        struct Doc {
            book: Book,
            bookmarks: Vec<String>,
            empty_map: BTreeMap<String, i32>,
            meta: BTreeMap<String, BTreeMap<String, i32>>,
        }

        let doc = Doc {
            book: Book {
                title: "tomet-shelf docs".into(),
                lang: "en".into(),
            },
            bookmarks: vec![],
            empty_map: BTreeMap::new(),
            meta: BTreeMap::from([
                ("1.0".into(), BTreeMap::from([("v".into(), 1)])),
                ("a.tmt".into(), BTreeMap::from([("v".into(), 2)])),
                ("a/b".into(), BTreeMap::from([("v".into(), 3)])),
                ("true".into(), BTreeMap::from([("v".into(), 4)])),
                ("true-ish".into(), BTreeMap::from([("v".into(), 5)])),
            ]),
        };

        let printed = to_string(&doc).unwrap();
        assert_eq!(
            printed,
            "\
book {
  title: \"tomet-shelf docs\"
  lang: en
}
bookmarks: ()
empty_map: ()
meta {
  \"1.0\" {
    v: 1
  }
  \"a.tmt\" {
    v: 2
  }
  \"a/b\" {
    v: 3
  }
  \"true\" {
    v: 4
  }
  true-ish {
    v: 5
  }
}"
        );
        assert_eq!(from_str::<Doc>(&printed).unwrap(), doc);
    }

    #[test]
    fn newtype_structs_and_ignored_unknown_fields_deserialize() {
        #[derive(Debug, PartialEq, Serialize, Deserialize)]
        struct Revision(String);

        #[derive(Debug, PartialEq, Serialize, Deserialize)]
        enum Mode {
            Auto,
            Manual(u32),
        }

        #[derive(Debug, PartialEq, Serialize, Deserialize)]
        struct ModeBox(Mode);

        #[derive(Debug, PartialEq, Serialize, Deserialize)]
        struct Chip {
            field: String,
            label: Option<String>,
        }

        #[derive(Debug, PartialEq, Serialize, Deserialize)]
        struct ChipBox(Chip);

        assert_eq!(
            from_str::<Revision>("1.10").unwrap(),
            Revision("1.10".into())
        );
        assert_eq!(
            from_str::<ModeBox>("Manual(7)").unwrap(),
            ModeBox(Mode::Manual(7))
        );
        assert_eq!(
            from_str::<ChipBox>(r#"(status, label: "Status")"#).unwrap(),
            ChipBox(Chip {
                field: "status".into(),
                label: Some("Status".into()),
            })
        );

        #[derive(Debug, PartialEq, Deserialize)]
        struct Partial {
            title: String,
        }

        let src = r#"
title: "Hello"
extra_call: Icon(flame)
extra_element: @icon(flame)
extra_auto: auto
"#;
        assert_eq!(
            from_str::<Partial>(src).unwrap(),
            Partial {
                title: "Hello".into()
            }
        );

        // An embedded element in a typed position still reports an error.
        let err = from_str::<Partial>("title: @icon(flame)").unwrap_err();
        assert!(
            err.to_string().contains("an embedded element"),
            "unexpected error: {err}"
        );
    }

    #[test]
    fn duplicate_map_keys_during_serialization_return_error() {
        struct DupMap;
        impl Serialize for DupMap {
            fn serialize<S: serde::Serializer>(
                &self,
                s: S,
            ) -> std::result::Result<S::Ok, S::Error> {
                use serde::ser::SerializeMap;
                let mut map = s.serialize_map(Some(2))?;
                map.serialize_entry("a", &1)?;
                map.serialize_entry("a", &2)?;
                map.end()
            }
        }

        let err = to_string(&DupMap).unwrap_err();
        assert!(err.to_string().contains("duplicate key `a`"), "{err}");
    }

    #[test]
    fn named_scopes_inside_tuples_deserialize_and_anonymous_braces_fail() {
        use std::collections::BTreeMap;

        #[derive(Debug, PartialEq, Deserialize)]
        struct Service {
            env: BTreeMap<String, String>,
        }

        let src = r#"
pipeline: (
  env {
    RUST_LOG: "info"
    COLOR: "always"
  }
)
"#;
        let top = from_str::<BTreeMap<String, Service>>(src).unwrap();
        assert_eq!(
            top["pipeline"].env,
            BTreeMap::from([
                ("COLOR".into(), "always".into()),
                ("RUST_LOG".into(), "info".into()),
            ])
        );

        let err = from_str::<BTreeMap<String, BTreeMap<String, String>>>(
            "pipeline: ({ RUST_LOG: \"info\" })\n",
        )
        .unwrap_err();
        assert!(
            err.to_string().contains("`{` cannot start a value"),
            "{err}"
        );
    }
}
