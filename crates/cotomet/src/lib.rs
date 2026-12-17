//! =[ cotomet ]
//!
//! The data language dual to tomet (`tmt` / `ctmt`): a lightweight, expressive
//! syntax for values, maps and sequences. This is the crate to depend on when
//! using cotomet from Rust.
//!
//! - [`parse_document`] reads standalone `.ctmt` data files (declarations, `key: value` entries,
//!   `name { ... }` scopes, and bare dotted keys expanded into nested `Tuple`s) into a
//!   [`File`] of data (`Scalar`, `Tuple`, `Constructor`, `Element`, and `Blocks` -- content,
//!   `key: [...]` or `key: | prose`), rejecting what stands for a value not yet known:
//!   expressions (`$...`), type slots (`<$...>`), and holes (`<?...>`).
//! - [`parse_document_with_expressions`] reads `.ctmt` files into [`tomet_ast::Document<tomet_ast::Value>`]
//!   for expression evaluation, formatting, or blueprint validation.
//! - [`mod@print`] and [`print_value`] (from `cotomet-print`, always available without `serde`)
//!   render pure cotomet [`Value`]s back into `.ctmt` data text with `name { ... }`
//!   scope expansion.
//!
//! =[ Features ]
//!
//! Default features: `default = ["serde"]`.
//!
//! - **serde** (default, via `serde_cotomet`): `from_str`, `from_str_with_header`,
//!   `from_value`, `to_string`, `to_value`, `SerdeError`, and `SerdeValue`.
//! - **edit** (opt-in, via `cotomet-edit`): `edit::{Document, EditError}` for
//!   comment- and format-preserving CST edits, plus `edit::{apply, ApplyError}` when
//!   combined with `serde`.
//! - **eval** (opt-in, via `cotomet-eval`): `eval` for evaluating `{$ macro... }` and
//!   `{$ var... }` expressions in `.ctmt` files.

pub use cotomet_print as print;
pub use cotomet_print::{
    MultilineComma, PrintOptions, TupleLayout, TupleLayoutMode, print_scope,
    print_scope_with_options, print_value, print_value_with_options,
};
#[cfg(feature = "serde")]
pub use serde_cotomet::{
    Error as SerdeError, Value as SerdeValue, from_member, from_scope, from_str,
    from_str_with_header, from_value, to_string, to_string_with_options, to_value,
};
pub use tomet_ast::cotomet::{
    Bindings, Document, Member, NotData, NotDataReason, Scope, Tuple, Value,
};
pub use tomet_ast::{Attribute, DuplicateKey, Element, Name, PlainValue};
pub use tomet_ast_parser::{Error, Result};
pub use tomet_scalar::Scalar;

/// Comment- and format-preserving CST editor for `.ctmt` documents (opt-in feature `edit`).
#[cfg(feature = "edit")]
pub mod edit {
    pub use cotomet_edit::{Document, EditError};

    /// Error returned by [`apply`] when serializing a Rust value or applying it to a [`Document`].
    #[cfg(feature = "serde")]
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub enum ApplyError {
        /// Serializing the Rust value into a cotomet [`crate::Value`] failed.
        Serde(crate::SerdeError),
        /// The serialized root value is not a keyed-only map [`crate::Tuple`].
        NonMapRoot,
        /// Applying the serialized [`crate::Scope`] onto the [`Document`] failed.
        Edit(EditError),
    }

    #[cfg(feature = "serde")]
    impl std::fmt::Display for ApplyError {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            match self {
                Self::Serde(err) => err.fmt(f),
                Self::NonMapRoot => f.write_str("root value must be a keyed-only map tuple"),
                Self::Edit(err) => err.fmt(f),
            }
        }
    }

    #[cfg(feature = "serde")]
    impl std::error::Error for ApplyError {
        fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
            match self {
                Self::Serde(err) => Some(err),
                Self::NonMapRoot => None,
                Self::Edit(err) => Some(err),
            }
        }
    }

    #[cfg(feature = "serde")]
    impl From<crate::SerdeError> for ApplyError {
        fn from(err: crate::SerdeError) -> Self {
            Self::Serde(err)
        }
    }

    #[cfg(feature = "serde")]
    impl From<EditError> for ApplyError {
        fn from(err: EditError) -> Self {
            Self::Edit(err)
        }
    }

    /// Serializes `value` via [`crate::to_value`], projects the root map and its
    /// non-empty nested maps into a [`crate::Scope`] (matching [`crate::to_string`]),
    /// and applies it in place onto `doc`, preserving leading declarations, comments,
    /// and formatting on untouched entries.
    ///
    /// Returns [`ApplyError::NonMapRoot`] if `value` does not serialize to a keyed-only
    /// map [`crate::Tuple`].
    #[cfg(feature = "serde")]
    pub fn apply<T: serde::Serialize + ?Sized>(
        doc: &mut Document,
        value: &T,
    ) -> std::result::Result<(), ApplyError> {
        let target = crate::to_value(value)?;
        let crate::Value::Tuple(tuple) = target else {
            return Err(ApplyError::NonMapRoot);
        };
        if !tuple.has_no_items() {
            return Err(ApplyError::NonMapRoot);
        }
        let scope = tuple_to_scope(tuple);
        doc.apply_scope(&scope)?;
        Ok(())
    }

    #[cfg(feature = "serde")]
    fn tuple_to_scope(tuple: crate::Tuple) -> crate::Scope {
        let entries = tuple
            .into_parts()
            .1
            .into_entries()
            .map(|(k, m)| {
                let member = match m {
                    crate::Member::Scope(s) => crate::Member::Scope(s),
                    crate::Member::Value(crate::Value::Tuple(t))
                        if !t.is_empty() && t.has_no_items() =>
                    {
                        crate::Member::Scope(tuple_to_scope(t))
                    }
                    crate::Member::Value(v) => crate::Member::Value(v),
                };
                (k, member)
            });
        crate::Scope::from_entries(entries)
    }
}

#[cfg(feature = "eval")]
pub use cotomet_eval as eval;

/// Parse a standalone cotomet file (`.ctmt`): declarations, then
/// `key: value` entries and `name { ... }` scopes (with bare dotted-key expansion).
///
/// Unquoted `$` expressions, type slots (`<$type>`), and holes (`<?...>`) are rejected at their
/// source position (this reader reads data only). Content (`key: [...]`, `key: | prose`) is data:
/// it is read as the Tomet it holds.
pub fn parse_document(src: &str) -> Result<Document> {
    tomet_ast_parser::parse_cotomet_document(src)
}

/// Parse an entire source string as a single pure cotomet [`Value`]
/// (supporting `name { ... }` scopes and bare dotted-key expansion).
///
/// Rejects expressions, type slots, and holes.
pub fn parse_value(src: &str) -> Result<Value> {
    tomet_ast_parser::parse_cotomet_value(src)
}

/// Parse a standalone cotomet file (`.ctmt`) allowing unquoted `{$ ... }` expressions
/// and type slots (`<$type>`) (e.g. for expression evaluation, formatting, or blueprints).
pub fn parse_document_with_expressions(src: &str) -> Result<tomet_ast::Document<tomet_ast::Scope>> {
    tomet_ast_parser::parse_data_document(src)
}

/// Parse an entire source string as a [`tomet_ast::Value`] allowing expressions and type slots.
pub fn parse_value_with_expressions(src: &str) -> Result<tomet_ast::Value> {
    tomet_ast_parser::parse_value(src)
}

pub mod syntax {
    pub use crate::{
        Attribute, Bindings, Document, Error, Member, Result, Scope, Tuple, Value, parse_document,
        parse_document_with_expressions, parse_value, parse_value_with_expressions,
    };

    pub fn parse_document_with<H>(
        _src: &str,
        _hook: &mut H,
    ) -> Result<tomet_ast::Document<tomet_ast::Scope>> {
        crate::parse_document_with_expressions(_src)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tomet_span::Span;

    fn text(s: &str) -> Value {
        Value::Scalar(Scalar::Text(s.to_string()))
    }

    fn map(entries: &[(&str, Value)]) -> Value {
        Value::Tuple(Tuple::from_named(
            entries.iter().map(|(k, v)| (k.to_string(), v.clone())),
        ))
    }

    fn scope_named(entries: &[(&str, Value)]) -> Scope {
        Scope::from_named(entries.iter().map(|(k, v)| (k.to_string(), v.clone())))
    }

    fn scope(entries: Vec<(&str, Member)>) -> Scope {
        Scope::from_entries(entries.into_iter().map(|(k, m)| (k.to_string(), m)))
    }

    fn declared(doc: &Document) -> Vec<(String, Option<Tuple>)> {
        doc.header
            .iter()
            .map(|d| {
                (
                    d.name.name.clone(),
                    d.args
                        .as_ref()
                        .map(|t| Tuple::try_from(t.clone()).expect("pure cotomet header args")),
                )
            })
            .collect()
    }

    #[test]
    fn pure_cotomet_data_model_accepts_all_four_data_variants() {
        let src = r##"
scalar: 42
flag: true
list: (a, b)
call: enum(card, 2)
element: @icon(flame, color: "#f97316")
"##;
        let file = parse_document(src).unwrap();
        let root = &file.body;
        assert_eq!(root.len(), 5);
        assert!(!root.is_empty());
        assert_eq!(root.get_value("scalar").and_then(Value::as_i64), Some(42));
        assert_eq!(root.get_value("flag").and_then(Value::as_bool), Some(true));
        let list = root.get_value("list").and_then(Value::as_tuple).unwrap();
        assert_eq!(
            list.unnamed().filter_map(Value::as_str).collect::<Vec<_>>(),
            ["a", "b"]
        );
        let (callee, args) = root
            .get_value("call")
            .and_then(Value::as_constructor)
            .unwrap();
        assert_eq!(callee, "enum");
        assert_eq!(args.nth_unnamed(0).and_then(Value::as_str), Some("card"));
        assert_eq!(args.nth_unnamed(1).and_then(Value::as_i64), Some(2));
        let el = root.get_value("element").and_then(Value::as_element).unwrap();
        assert_eq!(el.name, Name::bare("icon"));

        // Lossless upward conversion to `tomet_ast::Scope`
        let ast_scope: tomet_ast::Scope = file.body.clone().into();
        assert_eq!(Scope::try_from(ast_scope).unwrap(), file.body);
    }

    #[test]
    fn unquoted_expression_errors_in_data_only() {
        let res = parse_document("a: $macro.vocab(\"writ\", \"1.0.0\")\n");
        assert!(res.is_err());
        let err = res.unwrap_err();
        assert!(
            err.message
                .contains("an expression (`{$ ... }`, `$(...)`, `$name(...)`) is not read: this reader reads data only"),
            "{}",
            err.message
        );
        assert_eq!((err.line, err.column), (1, 4));
    }

    #[test]
    fn a_type_seat_is_not_data() {
        for (src, line, col) in [
            ("a: <$date>\n", 1, 4),
            ("a: (1, <$uuid()>)\n", 1, 8),
            ("m: (k: <$list(string)>)\n", 1, 8),
        ] {
            let err = parse_document(src).unwrap_err();
            assert!(
                err.message.contains("a type slot (`<$type>`) is not read"),
                "{src:?}: {}",
                err.message
            );
            assert_eq!((err.line, err.column), (line, col), "{src:?}: {err:?}");
        }
        // Only a seat is refused: text shaped like one in a string is a string.
        assert!(parse_document("a: \"<$date>\"\n").is_ok());
    }

    #[test]
    fn content_is_data_in_either_spelling() {
        for src in [
            "a: [hello]\n",
            "a: []\n",
            "a: | pipe text\n",
            "a: | first line\n   | second line\n",
            "a: (1, [ ])\n",
            "book {\n  body: [hello]\n}\n",
            "::meta(a: [])\n",
        ] {
            assert!(parse_document(src).is_ok(), "{src:?}");
        }
        let doc = parse_document("a: | one\n   | two\n").unwrap();
        let bracketed = parse_document("a: [one\ntwo]\n").unwrap();
        assert!(doc.body.get_value("a").unwrap().as_blocks().is_some());
        assert_eq!(doc.body, bracketed.body);
    }

    #[test]
    fn holes_are_rejected_with_exact_positions_in_data_only() {
        for (src, msg_part, line, col) in [
            ("a: <?matcher>\n", "a hole (`<?...>`) is not read", 1, 4),
            ("a: <?>\n", "a hole (`<?...>`) is not read", 1, 4),
            (
                "a: (1, <?m(2)>[hi])\n",
                "a hole (`<?...>`) is not read",
                1,
                8,
            ),
            (
                "book {\n  slot: <?m>\n}\n",
                "a hole (`<?...>`) is not read",
                2,
                9,
            ),
            ("::meta(a: <?m>)\n", "a hole (`<?...>`) is not read", 1, 11),
        ] {
            let err = parse_document(src).expect_err(src);
            assert!(
                err.message.contains(msg_part),
                "{src:?}: got {:?}",
                err.message
            );
            assert_eq!((err.line, err.column), (line, col), "{src:?}: {err:?}");
            // Non-declaration cases still parse when expressions/seats/holes are allowed.
            if !src.starts_with("::meta") {
                assert!(
                    parse_document_with_expressions(src).is_ok(),
                    "{src:?} should parse in expression mode"
                );
            }
        }
    }

    #[cfg(feature = "eval")]
    #[test]
    fn eval_feature_evaluates_expression() {
        let src = "::macro(vocab: \"vocabularies/$(1)/$(1)@$(2).vocabulary.tmt\")\na: $macro.vocab(\"writ\", \"1.0.0\")\n";
        let file = eval::eval_str(src, &[]).unwrap();
        assert_eq!(
            file.body.get_value("a"),
            Some(&tomet_ast::Value::Scalar(Scalar::Text(
                "vocabularies/writ/writ@1.0.0.vocabulary.tmt".to_string()
            )))
        );
    }

    #[test]
    fn a_file_may_open_with_declarations() {
        let f = parse_document(
            "// header\n::kind(catalog, 2)\n::use(deck)\n::meta(id: x, n: 1)\n\n\"a/b\": 1\nm: (k: v)\n",
        )
        .unwrap();
        assert_eq!(
            declared(&f),
            [
                (
                    "kind".to_string(),
                    Some(Tuple::from_unnamed([
                        text("catalog"),
                        Value::Scalar(Scalar::Int(2))
                    ])),
                ),
                ("use".to_string(), Some(Tuple::from_unnamed([text("deck")])),),
                (
                    "meta".to_string(),
                    Some(Tuple::from_named([
                        ("id".to_string(), text("x")),
                        ("n".to_string(), Value::Scalar(Scalar::Int(1))),
                    ])),
                ),
            ]
        );
        assert_eq!(
            f.body,
            scope_named(&[
                ("a/b", Value::Scalar(Scalar::Int(1))),
                ("m", map(&[("k", text("v"))]))
            ])
        );
    }

    #[test]
    fn a_declaration_holds_its_parentheses_and_a_comment_may_follow_it() {
        let f = parse_document("::x(a, b, c: 1) // note\n").unwrap();
        assert_eq!(
            declared(&f),
            [(
                "x".to_string(),
                Some(
                    Tuple::try_from_parts(
                        [text("a"), text("b")],
                        [("c".to_string(), Member::Value(Value::Scalar(Scalar::Int(1))))],
                    )
                    .unwrap()
                ),
            )]
        );
        // A declaration takes no `{...}`: what it holds is in its `(...)`.
        assert!(parse_document("::x(a){ c: 1 }\n").is_err());
        // `()` is a declaration's primary group, empty: `::draft` alone does not parse.
        let f = parse_document("::draft()\n").unwrap();
        assert_eq!(declared(&f), [("draft".to_string(), Some(Tuple::new()))]);
        assert!(parse_document("::draft\n").is_err());
    }

    #[test]
    fn a_declaration_reads_mixed_args_like_tmt() {
        let f = parse_document("::kind(note, version: 2)\n").unwrap();
        assert_eq!(
            f.header[0].args,
            Some(
                tomet_ast::Tuple::try_from_parts(
                    [tomet_ast::Value::Scalar(Scalar::Text("note".to_string()))],
                    [(
                        tomet_ast::EntryKey::from("version"),
                        tomet_ast::Member::Value(tomet_ast::Value::Scalar(Scalar::Int(2))),
                    )],
                )
                .unwrap()
            )
        );
    }

    #[test]
    fn a_file_with_only_a_header_has_an_empty_body() {
        let f = parse_document("::kind(catalog)\n").unwrap();
        assert_eq!(f.body, Scope::new());
        assert_eq!(f.header.len(), 1);
    }

    #[test]
    fn a_declaration_records_where_it_starts() {
        let f = parse_document("// c\n::kind(a)\n  ::use(b)\n").unwrap();
        assert_eq!(f.header[0].span, Span::new(5, 14));
        assert_eq!(f.header[1].span, Span::new(17, 25));
    }

    #[test]
    fn a_declaration_span_ends_at_the_last_group_delimiter() {
        let src = "::kind(a)   // comment\nkey: 1\n";
        let f = parse_document(src).unwrap();
        assert_eq!(f.header[0].span, Span::new(0, 9));
        assert_eq!(
            &src[f.header[0].span.start..f.header[0].span.end],
            "::kind(a)"
        );
    }

    #[test]
    fn a_declaration_below_the_first_entry_is_an_error_that_says_where_it_goes() {
        let err = parse_document("a: 1\n::kind(x)\n").unwrap_err();
        assert!(
            err.message.contains("top of the document"),
            "{}",
            err.message
        );
        assert_eq!((err.line, err.column), (2, 1));
    }

    #[test]
    fn what_is_not_a_declaration_is_what_it_was() {
        assert!(parse_document("::(x)\n").is_err());
        assert!(parse_document("::\n").is_err());
        assert_eq!(
            parse_document("a: std::vec\n").unwrap().body,
            scope_named(&[("a", text("std::vec"))])
        );
        assert!(parse_document("::kind(x)\nstray\n").is_err());
    }

    #[test]
    fn something_after_a_declaration_on_its_line_is_an_error() {
        assert!(parse_document("::kind(x) trailing\n").is_err());
        assert!(parse_document("::kind(x\n").is_err());
    }

    #[test]
    fn two_files_with_one_meaning_are_equal_whatever_their_offsets() {
        let a = parse_document("::kind(x)\na: 1\n").unwrap();
        let b = parse_document("\n\n::kind(x)   // c\n\na: 1\n").unwrap();
        assert_eq!(a, b);
    }

    #[test]
    fn a_file_is_a_map_of_keyed_entries() {
        assert_eq!(
            parse_document("a: 1\n// note\n\"b/c\": (x)\n")
                .unwrap()
                .body,
            scope_named(&[
                ("a", Value::Scalar(Scalar::Int(1))),
                ("b/c", Value::Tuple(Tuple::from_unnamed([text("x")]))),
            ])
        );
        assert_eq!(parse_document("").unwrap().body, Scope::new());
        assert_eq!(
            parse_document("// only a comment\n").unwrap().body,
            Scope::new()
        );
        assert!(parse_document("a: 1\n").unwrap().header.is_empty());
    }

    #[test]
    fn type_seat_in_key_position_is_rejected_in_data_mode_and_allowed_with_expressions() {
        let src = "<$string>: <$int>\n";
        let err = parse_document(src).unwrap_err();
        assert!(err.message.contains("type slot"), "{}", err.message);
        assert_eq!((err.line, err.column), (1, 1));

        let file = parse_document_with_expressions(src).unwrap();
        assert_eq!(
            file.body
                .bindings()
                .nth(0)
                .and_then(|(k, _)| k.as_type_slot())
                .map(|s| s.to_string())
                .as_deref(),
            Some("<$string>")
        );
    }

    #[test]
    fn scopes_and_dotted_keys_parse_into_scope_hierarchy() {
        let src = r#"book {
  title: "tomet-shelf docs"
  lang:  en
}
ui.markers {
  enable: true
  custom: (a.b: 1)
}
ui.hero_chips: (
  (status, label: "Status")
)
"a/b" {
  "c.tmt": 42
}
empty {}
"#;
        let file = parse_document(src).unwrap();
        let root = &file.body;
        assert_eq!(root.get_scope("empty"), Some(&Scope::new()));
        let ab = root.get_scope("a/b").expect("expected quoted scope");
        assert_eq!(ab.get_value("c.tmt"), Some(&Value::Scalar(Scalar::Int(42))));
        let ui = root.get_scope("ui").expect("expected merged ui scope");
        let markers = ui.get_scope("markers").expect("expected markers scope");
        assert_eq!(
            markers
                .get_value("custom")
                .and_then(Value::as_tuple)
                .and_then(|t| t.get_scope("a"))
                .and_then(|a| a.get_value("b")),
            Some(&Value::Scalar(Scalar::Int(1)))
        );
    }

    #[test]
    fn expressions_and_type_seats_inside_scopes_are_rejected_in_data_only_mode() {
        for (src, msg_part, line, col) in [
            (
                "::kind(shelf)\nbook {\n  title: $(var.title)\n}\n",
                "an expression",
                3,
                10,
            ),
            (
                "::kind(shelf)\nbook {\n  expr: {$ 1 + 2 }\n}\n",
                "an expression",
                3,
                9,
            ),
            (
                "::kind(shelf)\nui.markers {\n  date: <$date>\n}\n",
                "a type slot",
                3,
                9,
            ),
            (
                "::kind(shelf)\nbook {\n  <$string>: 1\n}\n",
                "a type slot",
                3,
                3,
            ),
        ] {
            let err = parse_document(src).expect_err(src);
            assert!(err.message.contains(msg_part), "{src:?}: {}", err.message);
            assert_eq!((err.line, err.column), (line, col), "{src:?}: {err:?}");
            assert!(
                parse_document_with_expressions(src).is_ok(),
                "{src:?} should parse in expression mode"
            );
        }
    }

    #[test]
    fn scope_errors_and_conflicts_in_cotomet_parse_document() {
        for (src, msg_part, line, col) in [
            (
                "book { title: \"a\" }\nbook.title: \"b\"\n",
                "duplicate key `book.title`",
                2,
                1,
            ),
            (
                "book: \"foo\"\nbook { title: \"a\" }\n",
                "cannot open `book` as a scope",
                2,
                1,
            ),
            ("a.b: 1\na.b.c: 2\n", "cannot open `a.b` as a scope", 2, 1),
            ("book: { title: \"a\" }\n", "`{` cannot start a value", 1, 7),
            (
                "custom: ({ title: \"a\" })\n",
                "`{` cannot start a value",
                1,
                10,
            ),
            ("call({ title: \"a\" })\n", "`{` cannot start a value", 1, 6),
            (
                "book {\n  title: \"a\"\n",
                "unterminated '{', expected '}'",
                1,
                6,
            ),
        ] {
            let err = parse_document(src).expect_err(src);
            assert!(err.message.contains(msg_part), "{src:?}: {}", err.message);
            assert_eq!((err.line, err.column), (line, col), "{src:?}: {err:?}");
        }

        let ok = parse_document(
            "::constructor(git { args.url { type: string } })\ncustom: (book { title: \"a\" })\n",
        )
        .unwrap();
        assert!(
            ok.header[0]
                .args
                .as_ref()
                .unwrap()
                .get_scope("git")
                .is_some()
        );
    }

    #[test]
    fn print_exports_work_without_serde() {
        let doc = scope(vec![
            (
                "book",
                Member::Scope(scope_named(&[
                    ("title", text("Guide")),
                    ("lang", text("en")),
                ])),
            ),
            (
                "tags",
                Member::Value(Value::Tuple(Tuple::from_unnamed([text("a"), text("b")]))),
            ),
        ]);
        let printed = print_scope(&doc);
        assert_eq!(
            printed,
            "book {\n  title: Guide\n  lang: en\n}\ntags: (a, b)"
        );
        assert_eq!(print::print_value(&text("hi")), "hi");
        assert_eq!(parse_document(&printed).unwrap().body, doc);
    }

    #[cfg(feature = "serde")]
    #[test]
    fn facade_serde_round_trip_and_headers() {
        use std::collections::BTreeMap;

        let src = r#"
::kind(shelf, version: "0.1.0")

title: "Guide"
lang:  en
"#;
        let (header, doc) = from_str_with_header::<BTreeMap<String, String>>(src).unwrap();
        assert_eq!(header.len(), 1);
        assert_eq!(header[0].name.name, "kind");
        assert_eq!(
            doc,
            BTreeMap::from([
                ("lang".into(), "en".into()),
                ("title".into(), "Guide".into()),
            ])
        );

        let printed = to_string(&doc).unwrap();
        assert_eq!(from_str::<BTreeMap<String, String>>(&printed).unwrap(), doc);
    }

    #[cfg(feature = "edit")]
    #[test]
    fn edit_feature_updates_document_without_serde() {
        let src = "// header comment\nbook {\n  title: \"Old\" // keep comment\n  lang:  en\n}\n";
        let mut doc = edit::Document::parse(src).unwrap();
        doc.set(&["book", "title"], Member::Value(text("New")))
            .unwrap();
        assert_eq!(
            doc.as_str(),
            "// header comment\nbook {\n  title: New // keep comment\n  lang:  en\n}\n"
        );
    }

    #[cfg(all(feature = "edit", feature = "serde"))]
    #[test]
    fn edit_apply_round_trips_serde_struct_preserving_comments_and_formatting() {
        use serde::{Deserialize, Serialize};

        #[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
        struct Book {
            title: String,
            lang: String,
        }

        #[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
        struct Markers {
            enable: bool,
            color: String,
        }

        #[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
        struct Ui {
            markers: Markers,
            chips: Vec<String>,
        }

        #[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
        struct Settings {
            book: Book,
            ui: Ui,
            refresh_ms: Option<u32>,
        }

        let src = r##"::kind(shelf, version: "0.1.0")

// Book metadata
book {
  title: "Initial Docs" // inline title comment
  lang:  en
}

// UI settings
ui.markers.enable: true
ui.markers.color:  "#f97316"
ui.chips:          (status, author)
refresh_ms:        500
"##;

        let mut doc = edit::Document::parse(src).unwrap();
        let mut settings: Settings = from_str(doc.as_str()).unwrap();

        settings.book.title = "Updated Docs".to_string();
        settings.ui.markers.enable = false;
        settings.ui.chips.push("updated".to_string());

        edit::apply(&mut doc, &settings).unwrap();

        let edited = doc.as_str();
        assert!(
            edited.contains("::kind(shelf, version: \"0.1.0\")"),
            "{edited}"
        );
        assert!(edited.contains("// Book metadata"), "{edited}");
        assert!(
            edited.contains("title: \"Updated Docs\" // inline title comment"),
            "{edited}"
        );
        assert!(edited.contains("lang:  en"), "{edited}");
        assert!(edited.contains("// UI settings"), "{edited}");
        assert!(edited.contains("ui.markers.enable: false"), "{edited}");
        assert!(
            edited.contains("ui.markers.color:  \"#f97316\""),
            "{edited}"
        );
        assert!(edited.contains("refresh_ms:        500"), "{edited}");

        assert_eq!(from_str::<Settings>(edited).unwrap(), settings);

        // Non-map root values fail cleanly via ApplyError::NonMapRoot.
        let err = edit::apply(&mut doc, &42_i32).unwrap_err();
        assert_eq!(err, edit::ApplyError::NonMapRoot);
        assert!(!err.to_string().is_empty());
    }
}
