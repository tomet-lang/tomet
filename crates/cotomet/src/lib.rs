//! =[ cotomet ]
//!
//! The data language dual to tomet (`tmt` / `ctmt`): a lightweight, expressive
//! syntax for values, maps and sequences. This is the crate to depend on when
//! using cotomet from Rust.
//!
//! - Top-level serde support is provided by `serde_cotomet`: [`from_str`] and
//!   [`to_string`] read and write Rust types as cotomet.
//! - [`parse_file`] reads standalone `.ctmt` data files (declarations, `key: value` entries,
//!   `name { ... }` scopes, and bare dotted keys expanded into nested `Tuple`s) into a [`File`].
//! - [`eval`] evaluates `{$ macro... }` and `{$ var... }` expressions in `.ctmt`
//!   files when the optional `eval` feature is enabled.

use tomet_position::LineIndex;
use tomet_span::Span;

pub use serde_cotomet::{
    Error as SerdeError, Value as SerdeValue, from_str, from_value, print_value, to_string,
    to_value,
};
pub type File = tomet_ast::File<tomet_ast::Value>;
pub use tomet_ast::{Declaration, Value};
pub use tomet_ast_parser::{Error, Result, parse_value};

#[cfg(feature = "eval")]
pub use cotomet_eval as eval;

/// Parse a standalone cotomet file (`.ctmt`): declarations, then
/// `key: value` entries and `name { ... }` scopes (with bare dotted-key expansion).
///
/// Unquoted `$` expressions and type seats (`<$type>`) are rejected (this reader reads data only).
pub fn parse_file(src: &str) -> Result<File> {
    let file = tomet_ast_parser::parse_data_file(src)?;
    if let Some((span, message)) = find_not_data(&file.body) {
        let at = LineIndex::new(src).line_col(span.start);
        return Err(Error {
            message: message.to_string(),
            line: at.line,
            column: at.column,
            offset: span.start,
        });
    }
    Ok(file)
}

/// Parse a standalone cotomet file (`.ctmt`) allowing unquoted `{$ ... }` expressions
/// (e.g. for expression evaluation or formatting).
pub fn parse_file_with_expressions(src: &str) -> Result<File> {
    tomet_ast_parser::parse_data_file(src)
}

/// The first thing in `v` that data does not hold, where it is and what to say of it: an
/// expression, or a type seat, which is a blueprint's.
fn find_not_data(v: &Value) -> Option<(Span, &'static str)> {
    match v {
        Value::Interp(interp) => Some((
            interp.span,
            "an expression (`{$ ... }`, `$(...)`, `$name(...)`) is not read: this reader reads data only",
        )),
        Value::TypeSeat(seat) => Some((
            seat.span,
            "a type seat (`<$type>`) is not read: this reader reads data only",
        )),
        Value::Tuple(tuple) | Value::Call(_, tuple) => tuple.entries().find_map(|entry| {
            if let Some(seat) = entry.type_seat_key() {
                return Some((
                    seat.span,
                    "a type seat (`<$type>`) is not read: this reader reads data only",
                ));
            }
            find_not_data(entry.value())
        }),
        _ => None,
    }
}

pub mod syntax {
    pub use crate::{File, parse_file, parse_file_with_expressions};
    pub use tomet_ast::{Declaration, Value};
    pub use tomet_ast_parser::{Error, Result, parse_value};

    pub fn parse_file_with<H>(_src: &str, _hook: &mut H) -> Result<File> {
        crate::parse_file_with_expressions(_src)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tomet_ast::{Tuple, TupleEntry};
    use tomet_scalar::Scalar;

    fn text(s: &str) -> Value {
        Value::Scalar(Scalar::Text(s.to_string()))
    }

    fn map(entries: &[(&str, Value)]) -> Value {
        Value::Tuple(Tuple::from_named(
            entries.iter().map(|(k, v)| (k.to_string(), v.clone())),
        ))
    }

    fn declared(file: &File) -> Vec<(String, Option<Tuple>, Option<Tuple>)> {
        file.header
            .iter()
            .map(|d| {
                (
                    d.name.name.clone(),
                    d.data.args.clone(),
                    d.data.value.as_ref().map(|v| v.as_data()),
                )
            })
            .collect()
    }

    #[test]
    fn unquoted_expression_errors_in_data_only() {
        let res = parse_file("a: $macro.vocab(\"writ\", \"1.0.0\")\n");
        assert!(res.is_err());
        let err = res.unwrap_err();
        assert!(
            err.message
                .contains("an expression (`{$ ... }`, `$(...)`, `$name(...)`) is not read: this reader reads data only"),
            "{}",
            err.message
        );
    }

    #[test]
    fn a_type_seat_is_not_data() {
        for src in [
            "a: <$date>\n",
            "a: (1, <$uuid()>)\n",
            "m: (k: <$list(string)>)\n",
        ] {
            let err = parse_file(src).unwrap_err();
            assert!(
                err.message.contains("a type seat (`<$type>`) is not read"),
                "{src:?}: {}",
                err.message
            );
        }
        // Only a seat is refused: text shaped like one in a string is a string.
        assert!(parse_file("a: \"<$date>\"\n").is_ok());
    }

    #[cfg(feature = "eval")]
    #[test]
    fn eval_feature_evaluates_expression() {
        let src = "::macro(vocab: \"vocabularies/$(1)/$(1)@$(2).vocabulary.tmt\")\na: $macro.vocab(\"writ\", \"1.0.0\")\n";
        let file = eval::eval_str(src, &[]).unwrap();
        let Value::Tuple(tuple) = file.body else {
            panic!("expected tuple");
        };
        assert_eq!(
            tuple.get("a"),
            Some(&Value::Scalar(Scalar::Text(
                "vocabularies/writ/writ@1.0.0.vocabulary.tmt".to_string()
            )))
        );
    }

    #[test]
    fn a_file_may_open_with_declarations() {
        let f = parse_file(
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
                    None
                ),
                (
                    "use".to_string(),
                    Some(Tuple::from_unnamed([text("deck")])),
                    None
                ),
                (
                    "meta".to_string(),
                    Some(Tuple::from_named([
                        ("id".to_string(), text("x")),
                        ("n".to_string(), Value::Scalar(Scalar::Int(1))),
                    ])),
                    None
                ),
            ]
        );
        assert_eq!(
            f.body,
            map(&[
                ("a/b", Value::Scalar(Scalar::Int(1))),
                ("m", map(&[("k", text("v"))]))
            ])
        );
    }

    #[test]
    fn a_declaration_may_have_both_groups_and_a_comment_after_it() {
        let f = parse_file("::x(a, b){ c: 1 } // note\n").unwrap();
        assert_eq!(
            declared(&f),
            [(
                "x".to_string(),
                Some(Tuple::from_unnamed([text("a"), text("b")])),
                Some(Tuple::from_named([(
                    "c".to_string(),
                    Value::Scalar(Scalar::Int(1))
                )]))
            )]
        );
        let f = parse_file("::x{ c: 1 }(a)\n").unwrap();
        assert_eq!(
            f.header[0].data.args,
            Some(Tuple::from_unnamed([text("a")]))
        );
        // `()` is a declaration's primary group, empty: `::draft` alone does not parse.
        let f = parse_file("::draft()\n").unwrap();
        assert_eq!(
            declared(&f),
            [("draft".to_string(), Some(Tuple::new()), None)]
        );
        assert!(parse_file("::draft\n").is_err());
    }

    #[test]
    fn a_declaration_reads_mixed_args_like_tmt() {
        let f = parse_file("::kind(note, version: 2)\n").unwrap();
        assert_eq!(
            f.header[0].data.args,
            Some(Tuple::from_entries([
                TupleEntry::unnamed(text("note")),
                TupleEntry::named("version", Value::Scalar(Scalar::Int(2))),
            ]))
        );
    }

    #[test]
    fn a_file_with_only_a_header_has_an_empty_body() {
        let f = parse_file("::kind(catalog)\n").unwrap();
        assert_eq!(f.body, Value::Tuple(Tuple::new()));
        assert_eq!(f.header.len(), 1);
    }

    #[test]
    fn a_declaration_records_where_it_starts() {
        let f = parse_file("// c\n::kind(a)\n  ::use(b)\n").unwrap();
        assert_eq!(f.header[0].span, Span::new(5, 14));
        assert_eq!(f.header[1].span, Span::new(17, 25));
    }

    #[test]
    fn a_declaration_span_ends_at_the_last_group_delimiter() {
        let src = "::kind(a)   // comment\nkey: 1\n";
        let f = parse_file(src).unwrap();
        assert_eq!(f.header[0].span, Span::new(0, 9));
        assert_eq!(
            &src[f.header[0].span.start..f.header[0].span.end],
            "::kind(a)"
        );
    }

    #[test]
    fn a_declaration_below_the_first_entry_is_an_error_that_says_where_it_goes() {
        let err = parse_file("a: 1\n::kind(x)\n").unwrap_err();
        assert!(err.message.contains("top of the file"), "{}", err.message);
        assert_eq!((err.line, err.column), (2, 1));
    }

    #[test]
    fn what_is_not_a_declaration_is_what_it_was() {
        assert!(parse_file("::(x)\n").is_err());
        assert!(parse_file("::\n").is_err());
        assert_eq!(
            parse_file("a: std::vec\n").unwrap().body,
            map(&[("a", text("std::vec"))])
        );
        assert!(parse_file("::kind(x)\nstray\n").is_err());
    }

    #[test]
    fn something_after_a_declaration_on_its_line_is_an_error() {
        assert!(parse_file("::kind(x) trailing\n").is_err());
        assert!(parse_file("::kind(x\n").is_err());
    }

    #[test]
    fn two_files_with_one_meaning_are_equal_whatever_their_offsets() {
        let a = parse_file("::kind(x)\na: 1\n").unwrap();
        let b = parse_file("\n\n::kind(x)   // c\n\na: 1\n").unwrap();
        assert_eq!(a, b);
    }

    #[test]
    fn a_file_is_a_map_of_keyed_entries() {
        assert_eq!(
            parse_file("a: 1\n// note\n\"b/c\": (x)\n").unwrap().body,
            map(&[
                ("a", Value::Scalar(Scalar::Int(1))),
                ("b/c", Value::Tuple(Tuple::from_unnamed([text("x")]))),
            ])
        );
        assert_eq!(parse_file("").unwrap().body, Value::Tuple(Tuple::new()));
        assert_eq!(
            parse_file("// only a comment\n").unwrap().body,
            Value::Tuple(Tuple::new())
        );
        assert!(parse_file("a: 1\n").unwrap().header.is_empty());
    }

    #[test]
    fn type_seat_in_key_position_is_rejected_in_data_mode_and_allowed_with_expressions() {
        let src = "<$string>: <$int>\n";
        let err = parse_file(src).unwrap_err();
        assert!(err.message.contains("type seat"), "{}", err.message);

        let file = parse_file_with_expressions(src).unwrap();
        let Value::Tuple(tuple) = &file.body else {
            panic!("expected tuple body");
        };
        assert_eq!(
            tuple
                .nth(0)
                .and_then(|e| e.type_seat_key())
                .map(|s| s.to_string())
                .as_deref(),
            Some("<$string>")
        );
    }

    #[test]
    fn scopes_and_dotted_keys_parse_identically_in_parse_file_and_parse_value() {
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
        let file = parse_file(src).unwrap();
        let val = parse_value(src).unwrap();
        assert_eq!(file.body, val);

        let Value::Tuple(root) = &file.body else {
            panic!("expected tuple");
        };
        assert_eq!(root.get("empty"), Some(&Value::Tuple(Tuple::new())));
        let Some(Value::Tuple(ab)) = root.get("a/b") else {
            panic!("expected quoted scope");
        };
        assert_eq!(ab.get("c.tmt"), Some(&Value::Scalar(Scalar::Int(42))));
        let Some(Value::Tuple(ui)) = root.get("ui") else {
            panic!("expected merged ui scope");
        };
        let Some(Value::Tuple(markers)) = ui.get("markers") else {
            panic!("expected markers scope");
        };
        assert_eq!(
            markers
                .get("custom")
                .and_then(|v| match v {
                    Value::Tuple(t) => t.get("a"),
                    _ => None,
                })
                .and_then(|v| match v {
                    Value::Tuple(t) => t.get("b"),
                    _ => None,
                }),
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
                "a type seat",
                3,
                9,
            ),
            (
                "::kind(shelf)\nbook {\n  <$string>: 1\n}\n",
                "a type seat",
                3,
                3,
            ),
        ] {
            let err = parse_file(src).expect_err(src);
            assert!(err.message.contains(msg_part), "{src:?}: {}", err.message);
            assert_eq!((err.line, err.column), (line, col), "{src:?}: {err:?}");
            assert!(
                parse_file_with_expressions(src).is_ok(),
                "{src:?} should parse in expression mode"
            );
        }
    }

    #[test]
    fn scope_errors_and_conflicts_in_cotomet_parse_file() {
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
                "custom: (book { title: \"a\" })\n",
                "not allowed inside `(...)`",
                1,
                15,
            ),
            (
                "book {\n  title: \"a\"\n",
                "unterminated '{', expected '}'",
                1,
                6,
            ),
        ] {
            let err = parse_file(src).expect_err(src);
            assert!(err.message.contains(msg_part), "{src:?}: {}", err.message);
            assert_eq!((err.line, err.column), (line, col), "{src:?}: {err:?}");
        }
    }
}
