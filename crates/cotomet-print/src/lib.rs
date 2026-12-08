//! =[ cotomet-print ]
//!
//! Pure, `serde`-free printer that renders cotomet [`Scope`]s, [`Bindings`], [`Member`]s,
//! and [`Value`]s back into cotomet (`.ctmt`) data text.
//!
//! - [`Member::Scope`] always renders as an open `name { ... }` scope block (or `name {}`
//!   when empty), preserving the distinction between open scopes and closed tuple values.
//! - [`Member::Value`] always renders as `key: <value>` (so a keyed tuple value renders as
//!   `key: (a: 1, b: 2)` and an empty tuple renders as `key: ()`).
//! - A root [`Scope`] renders its bindings without enclosing braces (an empty root scope
//!   produces `""`).
//! - A [`Tuple`] renders inline as `( ... )`, with positional items first, followed by
//!   keyed bindings (`key: value` for [`Member::Value`], `name { ... }` for [`Member::Scope`]).
//!   Calls render as `name( ... )` and embedded elements as `@name` or `@name( ... )`.
//! - Map keys are spelled via [`tomet_spelling::write_key`] (keeping numeric keys
//!   like `1.0` and value keywords like `true` bare while quoting dotted keys like
//!   `"a.tmt"`), and scope heads are spelled via [`tomet_spelling::write_scope_head`]
//!   (bare only for non-dotted identifiers, quoting `"a.tmt"`, `"1.0"`, `"a/b"`, etc.,
//!   because `ScopeHead` accepts only an identifier or a string literal).
//!
//! =[ Key Functions ]
//!
//! - [`print_scope`]: Render a root [`Scope`] as top-level cotomet document lines.
//! - [`print_bindings`]: Render [`Bindings`] as indented scope lines.
//! - [`print_scope_entry`]: Render a single `(key, Member)` entry in scope syntax with leading indentation.
//! - [`print_scope_block`]: Render a `name { ... }` scope block relative to its opening line.
//! - [`print_value`]: Render a closed [`Value`] in inline form (`(...)`, scalar, call, element).
//! - [`print_inline_value`]: Alias for [`print_value`].

use std::fmt::Write as _;

use tomet_ast::cotomet::{Bindings, Member, Scope, Tuple, Value};
use tomet_spelling::{write_key, write_scalar, write_scope_head};

/// Render a root [`Scope`] into top-level cotomet document text (no enclosing braces).
///
/// An empty [`Scope`] produces `""`. Each binding is emitted on its own line:
/// [`Member::Scope`] as a 2-space indented `name { ... }` block (or `name {}`),
/// and [`Member::Value`] as `key: <value>`.
pub fn print_scope(scope: &Scope) -> String {
    let mut out = String::new();
    write_bindings(scope.bindings(), 0, &mut out);
    out
}

/// Render [`Bindings`] as scope lines at indentation depth `indent` (2 spaces per level).
///
/// [`Member::Scope`] entries render as `name { ... }` blocks recursively;
/// [`Member::Value`] entries render inline as `key: <value>`.
pub fn print_bindings(bindings: &Bindings, indent: usize) -> String {
    let mut out = String::new();
    write_bindings(bindings, indent, &mut out);
    out
}

/// Render a single `(key, member)` entry in a scope context at indentation depth `indent`
/// (including `2 * indent` leading spaces on the first line).
///
/// [`Member::Scope`] renders as `<indent>name { ... }` (or `<indent>name {}`);
/// [`Member::Value`] renders as `<indent>key: <inline_value>`.
pub fn print_scope_entry(key: &str, member: &Member, indent: usize) -> String {
    let mut out = String::new();
    write_scope_entry(key, member, indent, &mut out);
    out
}

/// Render a `name { ... }` scope block at `indent` relative to the enclosing line.
///
/// The opening `name {` has no leading indentation, interior entries are indented
/// by `indent + 1`, and the closing `}` is indented by `indent`. An empty `scope`
/// renders as `name {}`.
pub fn print_scope_block(name: &str, scope: &Scope, indent: usize) -> String {
    let mut out = String::new();
    write_scope_block(name, scope, indent, &mut out);
    out
}

/// Render a closed [`Value`] into cotomet data text.
///
/// Tuples render as `( ... )` (with `()` for an empty tuple), scalars via
/// [`tomet_spelling::write_scalar`], constructors as `name( ... )`, and embedded elements
/// as `@name` or `@name( ... )`.
pub fn print_value(value: &Value) -> String {
    let mut out = String::new();
    write_inline_value(value, &mut out);
    out
}

/// Render any [`Value`] in inline form (`(...)`, scalar, constructor, element).
pub fn print_inline_value(value: &Value) -> String {
    print_value(value)
}

fn push_indent(indent: usize, out: &mut String) {
    for _ in 0..indent {
        out.push_str("  ");
    }
}

fn write_bindings(bindings: &Bindings, indent: usize, out: &mut String) {
    for (i, (name, member)) in bindings.entries().enumerate() {
        if i > 0 {
            out.push('\n');
        }
        write_scope_entry(name, member, indent, out);
    }
}

fn write_scope_entry(key: &str, member: &Member, indent: usize, out: &mut String) {
    push_indent(indent, out);
    match member {
        Member::Scope(scope) => write_scope_block(key, scope, indent, out),
        Member::Value(value) => {
            write_key(key, out);
            out.push_str(": ");
            write_inline_value(value, out);
        }
    }
}

fn write_scope_block(name: &str, scope: &Scope, indent: usize, out: &mut String) {
    write_scope_head(name, out);
    if scope.is_empty() {
        out.push_str(" {}");
        return;
    }
    out.push_str(" {\n");
    write_bindings(scope.bindings(), indent + 1, out);
    out.push('\n');
    push_indent(indent, out);
    out.push('}');
}

fn write_inline_scope(name: &str, scope: &Scope, out: &mut String) {
    write_scope_head(name, out);
    if scope.is_empty() {
        out.push_str(" {}");
        return;
    }
    out.push_str(" { ");
    for (i, (k, m)) in scope.entries().enumerate() {
        if i > 0 {
            out.push_str(", ");
        }
        write_inline_binding(k, m, out);
    }
    out.push_str(" }");
}

fn write_inline_binding(key: &str, member: &Member, out: &mut String) {
    match member {
        Member::Value(value) => {
            write_key(key, out);
            out.push_str(": ");
            write_inline_value(value, out);
        }
        Member::Scope(scope) => {
            write_inline_scope(key, scope, out);
        }
    }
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

fn write_args(tuple: &Tuple, out: &mut String) {
    let mut first = true;
    for item in tuple.items() {
        if !first {
            out.push_str(", ");
        }
        first = false;
        write_inline_value(item, out);
    }
    for (key, member) in tuple.bindings().entries() {
        if !first {
            out.push_str(", ");
        }
        first = false;
        write_inline_binding(key, member, out);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tomet_ast::{Data, Element, EntryKey, Name, Placement};
    use tomet_ast_parser::{parse_cotomet_document, parse_cotomet_value};
    use tomet_scalar::Scalar;
    use tomet_span::Span;

    fn text(s: &str) -> Value {
        Value::Scalar(Scalar::Text(s.into()))
    }

    fn int(n: i64) -> Value {
        Value::Scalar(Scalar::Int(n))
    }

    fn tuple_map(entries: &[(&str, Value)]) -> Value {
        Value::Tuple(Tuple::from_named(
            entries.iter().map(|(k, v)| (k.to_string(), v.clone())),
        ))
    }

    fn scope(entries: Vec<(&str, Member)>) -> Scope {
        Scope::from_entries(entries.into_iter().map(|(k, m)| (k.to_string(), m)))
    }

    #[test]
    fn print_value_handles_empty_scalars_tuples_calls_and_elements() {
        assert_eq!(print_value(&Value::Tuple(Tuple::new())), "()");
        assert_eq!(print_scope(&Scope::new()), "");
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
            print_value(&Value::Tuple(
                Tuple::try_from_parts(
                    [text("status")],
                    [("label".to_string(), Member::Value(text("Status")))],
                )
                .unwrap()
            )),
            "(status, label: Status)"
        );

        assert_eq!(
            print_value(&Value::Constructor(
                "Icon".into(),
                Tuple::try_from_parts(
                    [text("flame")],
                    [("color".to_string(), Member::Value(text("#f97316")))],
                )
                .unwrap(),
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
                args: Some(
                    tomet_ast::Tuple::try_from_parts(
                        [tomet_ast::Value::Scalar(Scalar::Text("flame".into()))],
                        [(
                            EntryKey::from("color"),
                            tomet_ast::Member::Value(tomet_ast::Value::Scalar(Scalar::Text(
                                "#f97316".into(),
                            ))),
                        )],
                    )
                    .unwrap(),
                ),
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
    fn print_scope_preserves_scopes_vs_tuple_values_and_quotes_keys_and_heads() {
        let doc = scope(vec![
            (
                "book",
                Member::Scope(scope(vec![
                    ("title", Member::Value(text("tomet-shelf docs"))),
                    ("lang", Member::Value(text("en"))),
                ])),
            ),
            (
                "closed",
                Member::Value(tuple_map(&[("a", int(1)), ("b", int(2))])),
            ),
            ("empty_scope", Member::Scope(Scope::new())),
            ("empty_tuple", Member::Value(Value::Tuple(Tuple::new()))),
            (
                "list",
                Member::Value(Value::Tuple(Tuple::from_unnamed([text("a"), text("b")]))),
            ),
            (
                "meta",
                Member::Scope(scope(vec![
                    ("1.0", Member::Scope(scope(vec![("v", Member::Value(int(1)))]))),
                    (
                        "a.tmt",
                        Member::Scope(scope(vec![("v", Member::Value(int(2)))])),
                    ),
                    (
                        "a/b",
                        Member::Scope(scope(vec![("v", Member::Value(int(3)))])),
                    ),
                    (
                        "true",
                        Member::Scope(scope(vec![("v", Member::Value(int(4)))])),
                    ),
                    (
                        "true-ish",
                        Member::Scope(scope(vec![("v", Member::Value(int(5)))])),
                    ),
                ])),
            ),
            ("1.0", Member::Value(text("scalar-num-key"))),
            ("a.tmt", Member::Value(text("scalar-dot-key"))),
            ("true", Member::Value(text("scalar-kw-key"))),
        ]);

        let printed = print_scope(&doc);
        assert_eq!(
            printed,
            "\
book {
  title: \"tomet-shelf docs\"
  lang: en
}
closed: (a: 1, b: 2)
empty_scope {}
empty_tuple: ()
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
    fn print_inline_value_preserves_nested_scopes_and_tuples() {
        let nested = tuple_map(&[("a.tmt", int(1)), ("sub", tuple_map(&[("x", int(2))]))]);
        assert_eq!(print_inline_value(&nested), "(\"a.tmt\": 1, sub: (x: 2))");
        assert_eq!(print_inline_value(&Value::Tuple(Tuple::new())), "()");

        let printed = print_inline_value(&nested);
        assert_eq!(parse_cotomet_value(&printed).unwrap(), nested);

        let with_scope = Value::Tuple(
            Tuple::try_from_parts(
                [int(1)],
                [(
                    "b".to_string(),
                    Member::Scope(scope(vec![("c", Member::Value(int(2)))])),
                )],
            )
            .unwrap(),
        );
        let printed_with_scope = print_inline_value(&with_scope);
        assert_eq!(printed_with_scope, "(1, b { c: 2 })");
        assert_eq!(parse_cotomet_value(&printed_with_scope).unwrap(), with_scope);
    }

    #[test]
    fn scope_helpers_format_blocks_and_indented_entries() {
        let nested_scope = scope(vec![("enable", Member::Value(Value::Scalar(Scalar::Bool(true))))]);
        assert_eq!(
            print_scope_entry("title", &Member::Value(text("Guide")), 1),
            "  title: Guide"
        );
        assert_eq!(
            print_scope_entry("empty", &Member::Value(Value::Tuple(Tuple::new())), 1),
            "  empty: ()"
        );
        assert_eq!(
            print_scope_entry("markers", &Member::Scope(nested_scope.clone()), 1),
            "  markers {\n    enable: true\n  }"
        );

        assert_eq!(
            print_scope_block("markers", &nested_scope, 1),
            "markers {\n    enable: true\n  }"
        );
        assert_eq!(print_scope_block("a.tmt", &Scope::new(), 1), "\"a.tmt\" {}");

        let body = Bindings::from_entries([
            ("title".to_string(), Member::Value(text("Guide"))),
            ("markers".to_string(), Member::Scope(nested_scope)),
        ]);
        assert_eq!(
            print_bindings(&body, 1),
            "  title: Guide\n  markers {\n    enable: true\n  }"
        );
    }
}
