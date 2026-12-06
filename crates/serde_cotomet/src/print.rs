//! Renders a [`Value`] back into cotomet data text:
//!
//! - A top-level tuple whose entries all have keys is written as a root scope
//!   (no enclosing parentheses): scalar/list/call entries render as `key: value`,
//!   empty tuples render as `key: ()`, and non-empty nested all-named maps render as
//!   2-space indented `name { ... }` scope blocks recursively.
//! - Any other tuple (positional, mixed, or nested inside parentheses) renders as
//!   `( ... )`, with `key: value` for a named entry and the value alone for an unnamed
//!   one. Calls render as `name( ... )` and embedded elements as `@name` or `@name( ... )`.
//!
//! Map keys are spelled via [`tomet_spelling::write_cotomet_key`] (keeping numeric
//! keys like `1.0` and value keywords like `true` bare while quoting dotted keys like
//! `"a.tmt"`), and scope heads are spelled via [`tomet_spelling::write_scope_head`]
//! (bare only for non-dotted identifiers, quoting `"a.tmt"`, `"1.0"`, `"a/b"`, etc.,
//! because `ScopeHead` accepts only an identifier or a string literal).

use std::fmt::Write as _;

use tomet_ast::cotomet::{Tuple, TupleEntry, Value};
use tomet_spelling::{write_cotomet_key, write_scalar, write_scope_head};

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

/// Renders the entries of a scope context (top-level all-named tuple or the body
/// of a `name { ... }` scope block) at indentation depth `indent`.
fn write_scope_entries(tuple: &Tuple, indent: usize, out: &mut String) {
    for (i, (name, value)) in tuple.named().enumerate() {
        if i > 0 {
            out.push('\n');
        }
        push_indent(indent, out);
        if let Some(nested) = as_non_empty_map(value) {
            write_scope_head(name, out);
            out.push_str(" {\n");
            write_scope_entries(nested, indent + 1, out);
            out.push('\n');
            push_indent(indent, out);
            out.push('}');
        } else {
            write_cotomet_key(name, out);
            out.push_str(": ");
            write_inline_value(value, out);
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
        Value::Call(name, args) => {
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

fn write_entry(entry: &TupleEntry, out: &mut String) {
    if let Some(name) = entry.key() {
        write_cotomet_key(name, out);
        out.push_str(": ");
    }
    write_inline_value(entry.value(), out);
}

fn write_args(tuple: &Tuple, out: &mut String) {
    for (i, entry) in tuple.entries().enumerate() {
        if i > 0 {
            out.push_str(", ");
        }
        write_entry(entry, out);
    }
}
