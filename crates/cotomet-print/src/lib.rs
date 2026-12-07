//! =[ cotomet-print ]
//!
//! Pure, `serde`-free printer that renders [`Value`]s back into cotomet (`.ctmt`)
//! data text.
//!
//! - A top-level tuple whose entries all have keys is written as a root scope
//!   (no enclosing parentheses): scalar, list, call, and element entries render as
//!   `key: value`, empty tuples render as `key: ()`, and non-empty nested all-named
//!   maps render as 2-space indented `name { ... }` scope blocks recursively.
//! - Any other tuple (positional, mixed, or nested inside parentheses) renders inline
//!   as `( ... )`, with `key: value` for a named entry and the value alone for an
//!   unnamed one. Calls render as `name( ... )` and embedded elements as `@name` or
//!   `@name( ... )`.
//! - Map keys are spelled via [`tomet_spelling::write_key`] (keeping numeric keys
//!   like `1.0` and value keywords like `true` bare while quoting dotted keys like
//!   `"a.tmt"`), and scope heads are spelled via [`tomet_spelling::write_scope_head`]
//!   (bare only for non-dotted identifiers, quoting `"a.tmt"`, `"1.0"`, `"a/b"`, etc.,
//!   because `ScopeHead` accepts only an identifier or a string literal).
//!
//! =[ Key Functions ]
//!
//! - [`print_value`]: Render a top-level [`Value`] as a root scope or inline value.
//! - [`print_inline_value`]: Render any [`Value`] in inline form (`(...)`, scalar, call, element).
//! - [`print_tuple_entry`]: Render one [`TupleEntry`] in inline tuple syntax.
//! - [`print_scope_entries`]: Render named entries of a [`Tuple`] as indented scope lines.
//! - [`print_scope_entry`]: Render a single named entry in scope syntax with leading indentation.
//! - [`print_scope_block`]: Render a `name { ... }` scope block relative to its opening line.

use std::fmt::Write as _;

use tomet_ast::cotomet::{Tuple, TupleEntry, Value};
use tomet_spelling::{write_key, write_scalar, write_scope_head};

/// Render a top-level [`Value`] into cotomet data text.
///
/// - An empty [`Tuple`] produces `""`.
/// - A non-empty all-named [`Tuple`] is emitted as root scope entries without
///   enclosing parentheses, expanding nested non-empty all-named maps into
///   2-space indented `name { ... }` scope blocks recursively.
/// - Any other [`Value`] is emitted inline via [`print_inline_value`].
pub fn print_value(value: &Value) -> String {
    let mut out = String::new();
    match value {
        Value::Tuple(tuple) if tuple.is_empty() => {}
        Value::Tuple(tuple) if tuple.has_no_unnamed() => {
            write_scope_entries(tuple, 0, &mut out);
        }
        _ => write_inline_value(value, &mut out),
    }
    out
}

/// Render any [`Value`] in inline form without expanding maps into `name { ... }`
/// scope blocks.
///
/// Tuples render as `( ... )` (with `()` for an empty tuple), scalars via
/// [`tomet_spelling::write_scalar`], calls as `name( ... )`, and embedded elements
/// as `@name` or `@name( ... )`.
pub fn print_inline_value(value: &Value) -> String {
    let mut out = String::new();
    write_inline_value(value, &mut out);
    out
}

/// Render a single [`TupleEntry`] in inline tuple syntax (`key: value` for a named
/// entry, or `value` alone for an unnamed entry).
pub fn print_tuple_entry(entry: &TupleEntry) -> String {
    let mut out = String::new();
    write_tuple_entry(entry, &mut out);
    out
}

/// Render the named entries of `tuple` as scope lines at indentation depth `indent`
/// (2 spaces per level).
///
/// Non-empty all-named child maps are expanded into `name { ... }` scope blocks
/// recursively; all other values (including empty tuples) are rendered inline as
/// `key: value`.
pub fn print_scope_entries(tuple: &Tuple, indent: usize) -> String {
    let mut out = String::new();
    write_scope_entries(tuple, indent, &mut out);
    out
}

/// Render a single named entry `(key, value)` in a scope context at indentation
/// depth `indent` (including `2 * indent` leading spaces on the first line).
///
/// If `value` is a non-empty all-named [`Tuple`], this emits an indented
/// `scope_head { ... }` block; otherwise it emits `<indent>key: <inline_value>`.
pub fn print_scope_entry(key: &str, value: &Value, indent: usize) -> String {
    let mut out = String::new();
    write_scope_entry(key, value, indent, &mut out);
    out
}

/// Render a `name { ... }` scope block at `indent` relative to the enclosing line.
///
/// The opening `name {` has no leading indentation, interior entries are indented
/// by `indent + 1`, and the closing `}` is indented by `indent`. An empty `tuple`
/// renders as `name {}`.
pub fn print_scope_block(name: &str, tuple: &Tuple, indent: usize) -> String {
    let mut out = String::new();
    write_scope_block(name, tuple, indent, &mut out);
    out
}

fn as_non_empty_map(value: &Value) -> Option<&Tuple> {
    match value {
        Value::Tuple(tuple) if !tuple.is_empty() && tuple.has_no_unnamed() => Some(tuple),
        _ => None,
    }
}

fn push_indent(indent: usize, out: &mut String) {
    for _ in 0..indent {
        out.push_str("  ");
    }
}

fn write_scope_entries(tuple: &Tuple, indent: usize, out: &mut String) {
    for (i, (name, value)) in tuple.named().enumerate() {
        if i > 0 {
            out.push('\n');
        }
        write_scope_entry(name, value, indent, out);
    }
}

fn write_scope_entry(key: &str, value: &Value, indent: usize, out: &mut String) {
    push_indent(indent, out);
    if let Some(nested) = as_non_empty_map(value) {
        write_scope_block(key, nested, indent, out);
    } else {
        write_key(key, out);
        out.push_str(": ");
        write_inline_value(value, out);
    }
}

fn write_scope_block(name: &str, tuple: &Tuple, indent: usize, out: &mut String) {
    write_scope_head(name, out);
    if tuple.is_empty() {
        out.push_str(" {}");
        return;
    }
    out.push_str(" {\n");
    write_scope_entries(tuple, indent + 1, out);
    out.push('\n');
    push_indent(indent, out);
    out.push('}');
}

fn write_inline_value(value: &Value, out: &mut String) {
    match value {
        Value::Tuple(tuple) => {
            out.push('(');
            write_args(tuple, out);
            out.push(')');
        }
        Value::Scalar(s) => write_scalar(s, out),
        Value::Constructor(name, args) => {
            out.push_str(name);
            out.push('(');
            write_args(args, out);
            out.push(')');
        }
        Value::Element(el) => {
            let _ = write!(out, "@{}", el.name);
            if let Some(args) = &el.data.args {
                out.push('(');
                if let Ok(pure_args) = Tuple::try_from(args.clone()) {
                    write_args(&pure_args, out);
                }
                out.push(')');
            }
        }
    }
}

fn write_tuple_entry(entry: &TupleEntry, out: &mut String) {
    if let Some(name) = entry.key() {
        write_key(name, out);
        out.push_str(": ");
    }
    write_inline_value(entry.value(), out);
}

fn write_args(tuple: &Tuple, out: &mut String) {
    for (i, entry) in tuple.entries().enumerate() {
        if i > 0 {
            out.push_str(", ");
        }
        write_tuple_entry(entry, out);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tomet_ast::{Data, Element, Name, Placement};
    use tomet_ast_parser::{parse_cotomet_document, parse_cotomet_value};
    use tomet_scalar::Scalar;
    use tomet_span::Span;

    fn text(s: &str) -> Value {
        Value::Scalar(Scalar::Text(s.into()))
    }

    fn int(n: i64) -> Value {
        Value::Scalar(Scalar::Int(n))
    }

    fn map(entries: &[(&str, Value)]) -> Value {
        Value::Tuple(Tuple::from_named(
            entries.iter().map(|(k, v)| (k.to_string(), v.clone())),
        ))
    }

    #[test]
    fn print_value_handles_empty_scalars_tuples_calls_and_elements() {
        assert_eq!(print_value(&Value::Tuple(Tuple::new())), "");
        assert_eq!(print_value(&Value::Scalar(Scalar::None)), "none");
        assert_eq!(print_value(&Value::Scalar(Scalar::Auto)), "auto");
        assert_eq!(print_value(&Value::Scalar(Scalar::Bool(true))), "true");
        assert_eq!(print_value(&int(42)), "42");
        assert_eq!(print_value(&Value::Scalar(Scalar::Float(1.0))), "1.0");
        assert_eq!(
            print_value(&Value::Scalar(Scalar::Float(f64::NAN))),
            "float(nan)"
        );
        assert_eq!(
            print_value(&Value::Scalar(Scalar::Number("1.10".into()))),
            "1.10"
        );
        assert_eq!(print_value(&text("plain")), "plain");
        assert_eq!(print_value(&text("has space")), "\"has space\"");

        assert_eq!(
            print_value(&Value::Tuple(Tuple::from_unnamed([int(1), int(2)]))),
            "(1, 2)"
        );
        assert_eq!(
            print_value(&Value::Tuple(Tuple::from_entries([
                TupleEntry::unnamed(text("status")),
                TupleEntry::named("label", text("Status")),
            ]))),
            "(status, label: Status)"
        );

        assert_eq!(
            print_value(&Value::Constructor(
                "Icon".into(),
                Tuple::from_entries([
                    TupleEntry::unnamed(text("flame")),
                    TupleEntry::named("color", text("#f97316")),
                ]),
            )),
            "Icon(flame, color: #f97316)"
        );

        let bare_el = Element {
            name: Name::bare("badge"),
            placement: Placement::Inline,
            data: Data::default(),
            content: None,
            id: None,
            connects: Vec::new(),
            span: Span::new(0, 6),
        };
        assert_eq!(print_value(&Value::Element(Box::new(bare_el))), "@badge");

        let args_el = Element {
            name: Name::namespaced("ui", "icon"),
            placement: Placement::Inline,
            data: Data {
                args: Some(tomet_ast::Tuple::from_entries([
                    tomet_ast::TupleEntry::unnamed(tomet_ast::Value::Scalar(Scalar::Text(
                        "flame".into(),
                    ))),
                    tomet_ast::TupleEntry::named(
                        "color",
                        tomet_ast::Value::Scalar(Scalar::Text("#f97316".into())),
                    ),
                ])),
                meta: None,
            },
            content: None,
            id: None,
            connects: Vec::new(),
            span: Span::new(0, 20),
        };
        assert_eq!(
            print_value(&Value::Element(Box::new(args_el))),
            "@ui.icon(flame, color: #f97316)"
        );
    }

    #[test]
    fn print_value_expands_nested_maps_as_scopes_and_quotes_keys_and_heads() {
        let doc = map(&[
            (
                "book",
                map(&[("title", text("tomet-shelf docs")), ("lang", text("en"))]),
            ),
            ("empty", Value::Tuple(Tuple::new())),
            (
                "list",
                Value::Tuple(Tuple::from_unnamed([text("a"), text("b")])),
            ),
            (
                "meta",
                map(&[
                    ("1.0", map(&[("v", int(1))])),
                    ("a.tmt", map(&[("v", int(2))])),
                    ("a/b", map(&[("v", int(3))])),
                    ("true", map(&[("v", int(4))])),
                    ("true-ish", map(&[("v", int(5))])),
                ]),
            ),
            ("1.0", text("scalar-num-key")),
            ("a.tmt", text("scalar-dot-key")),
            ("true", text("scalar-kw-key")),
        ]);

        let printed = print_value(&doc);
        assert_eq!(
            printed,
            "\
book {
  title: \"tomet-shelf docs\"
  lang: en
}
empty: ()
list: (a, b)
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
}
1.0: scalar-num-key
\"a.tmt\": scalar-dot-key
true: scalar-kw-key"
        );

        let parsed = parse_cotomet_document(&printed).expect("printed root scope parses back");
        assert_eq!(parsed.body, doc);
    }

    #[test]
    fn print_inline_value_and_tuple_entry_keep_maps_inline() {
        let nested = map(&[("a.tmt", int(1)), ("sub", map(&[("x", int(2))]))]);
        assert_eq!(print_inline_value(&nested), "(\"a.tmt\": 1, sub: (x: 2))");
        assert_eq!(print_inline_value(&Value::Tuple(Tuple::new())), "()");
        assert_eq!(
            print_tuple_entry(&TupleEntry::named("a.tmt", map(&[("k", int(1))]))),
            "\"a.tmt\": (k: 1)"
        );
        assert_eq!(print_tuple_entry(&TupleEntry::unnamed(int(7))), "7");

        let printed = print_inline_value(&nested);
        assert_eq!(parse_cotomet_value(&printed).unwrap(), nested);
    }

    #[test]
    fn scope_helpers_format_blocks_and_indented_entries() {
        let nested = map(&[("enable", Value::Scalar(Scalar::Bool(true)))]);
        assert_eq!(
            print_scope_entry("title", &text("Guide"), 1),
            "  title: Guide"
        );
        assert_eq!(
            print_scope_entry("empty", &Value::Tuple(Tuple::new()), 1),
            "  empty: ()"
        );
        assert_eq!(
            print_scope_entry("markers", &nested, 1),
            "  markers {\n    enable: true\n  }"
        );

        let Value::Tuple(entries) = &nested else {
            unreachable!()
        };
        assert_eq!(
            print_scope_block("markers", entries, 1),
            "markers {\n    enable: true\n  }"
        );
        assert_eq!(print_scope_block("a.tmt", &Tuple::new(), 1), "\"a.tmt\" {}");

        let body = Tuple::from_named([("title".into(), text("Guide")), ("markers".into(), nested)]);
        assert_eq!(
            print_scope_entries(&body, 1),
            "  title: Guide\n  markers {\n    enable: true\n  }"
        );
    }
}
