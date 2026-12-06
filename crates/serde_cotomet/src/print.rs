//! Renders a [`Value`] back into cotomet data text:
//! a top-level tuple whose entries all have names is written as bare `key: value`
//! lines (no enclosing parentheses); any other tuple is `( ... )`, with `key: value`
//! for a named entry and the value alone for an unnamed one. Calls render as
//! `name( ... )` and embedded elements as `@name` or `@name( ... )`.
//!
//! Map keys are spelled via [`tomet_spelling::write_cotomet_key`] so literal keys
//! containing `.` (such as `"a.tmt"`) are quoted instead of expanding as bare dotted paths.

use std::fmt::Write as _;

use tomet_ast::cotomet::{Tuple, TupleEntry, Value};
use tomet_spelling::{write_cotomet_key, write_scalar};

pub fn print_value(value: &Value) -> String {
    let mut out = String::new();
    write_value(value, &mut out, true);
    out
}

fn write_value(value: &Value, out: &mut String, top_level: bool) {
    match value {
        Value::Tuple(tuple) => {
            if tuple.is_empty() {
                if !top_level {
                    out.push_str("()");
                }
            } else if top_level && tuple.has_no_unnamed() {
                write_top_level_lines(tuple, out);
            } else {
                out.push('(');
                write_args(tuple, out);
                out.push(')');
            }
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
    write_value(entry.value(), out, false);
}

fn write_args(tuple: &Tuple, out: &mut String) {
    for (i, entry) in tuple.entries().enumerate() {
        if i > 0 {
            out.push_str(", ");
        }
        write_entry(entry, out);
    }
}

/// The top level of a document whose entries all have keys is written as bare
/// `key: value` lines, with no enclosing `( )`.
fn write_top_level_lines(tuple: &Tuple, out: &mut String) {
    for (i, entry) in tuple.entries().enumerate() {
        if i > 0 {
            out.push('\n');
        }
        write_entry(entry, out);
    }
}
