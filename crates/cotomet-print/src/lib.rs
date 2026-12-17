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
//!   Calls render as `name( ... )`.
//! - What a value holds of Tomet is written by `tomet-printer` (with its default
//!   configuration), so nothing of it is lost: an embedded element (`@name(...)[...]{...}#(id)`,
//!   whose `(args)` follow `tuple_layout` with [`PrintOptions::expand_calls`]), and content.
//! - Content ([`Value::Blocks`]) is written as a `|` run (`key: | prose`, each later line's `|`
//!   in the column of the first) wherever the value ends its line: a scope entry, a value
//!   printed alone, an entry of a multi-line tuple (which takes no comma after it: on the run's
//!   line a comma would be prose). A tuple that holds content is laid out over lines, so its
//!   content ends a line too; only a tuple forced onto one line ([`TupleLayout::Inline`])
//!   writes it as `[...]`.
//! - Map keys are spelled via [`tomet_spelling::write_key`] (keeping numeric keys
//!   like `1.0` and value keywords like `true` bare while quoting dotted keys like
//!   `"a.tmt"`), and scope heads are spelled via [`tomet_spelling::write_scope_head`]
//!   (bare only for non-dotted identifiers, quoting `"a.tmt"`, `"1.0"`, `"a/b"`, etc.,
//!   because `ScopeHead` accepts only an identifier or a string literal).
//!
//! =[ Key Functions ]
//!
//! - [`print_scope`] / [`print_scope_with_options`]: Render a root [`Scope`] as top-level cotomet document lines.
//! - [`print_bindings`] / [`print_bindings_with_options`]: Render [`Bindings`] as indented scope lines.
//! - [`print_scope_entry`] / [`print_scope_entry_with_options`]: Render a single `(key, Member)` entry in scope syntax with leading indentation.
//! - [`print_scope_block`] / [`print_scope_block_with_options`]: Render a `name { ... }` scope block relative to its opening line.
//! - [`print_value`] / [`print_value_with_options`]: Render a closed [`Value`] (`(...)`, scalar, call, element, content).
//! - [`print_value_continuing`]: Render a closed [`Value`] as the rest of a line that already holds some text.
//! - [`print_inline_value`]: Render a closed [`Value`] where more may follow it on its line.

use tomet_ast::cotomet::{Bindings, Member, Scope, Tuple, Value};
use tomet_ast::{Block, Element};
use tomet_config::PrinterConfig;
use tomet_spelling::{write_key, write_scalar, write_scope_head};
pub use tomet_style::{MultilineComma, TupleLayout, TupleLayoutMode};

/// Configuration options controlling how `cotomet-print` renders scopes and values.
///
/// [`PrintOptions::default()`] uses [`TupleLayout::auto()`] (`max_width = 80`,
/// `expand_nested = true`), `MultilineComma::Never`, `indent_width = 2`, and
/// `expand_calls = false` so flat short tuples stay inline while nested or wide
/// tuples expand cleanly onto multiple lines. Use [`PrintOptions::compact()`] to force
/// single-line inline tuples everywhere.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PrintOptions {
    /// How `(...)` tuples are laid out across lines.
    pub tuple_layout: TupleLayout,
    /// Comma style for entries inside a multi-line `(...)` tuple.
    pub multiline_comma: MultilineComma,
    /// Number of spaces per indentation level.
    pub indent_width: usize,
    /// Whether `Constructor(...)` and `@elem(...)` arguments also follow `tuple_layout`. The
    /// rest of an element (its content, `{...}`, id and connects) is Tomet, written by
    /// `tomet-printer` either way.
    pub expand_calls: bool,
}

impl Default for PrintOptions {
    fn default() -> Self {
        Self {
            tuple_layout: TupleLayout::auto(),
            multiline_comma: MultilineComma::Never,
            indent_width: 2,
            expand_calls: false,
        }
    }
}

impl PrintOptions {
    /// Compact preset that keeps all tuples on a single line ([`TupleLayout::Inline`]).
    pub const fn compact() -> Self {
        Self {
            tuple_layout: TupleLayout::Inline,
            multiline_comma: MultilineComma::Never,
            indent_width: 2,
            expand_calls: false,
        }
    }

    /// Set the tuple layout policy.
    pub const fn with_tuple_layout(mut self, tuple_layout: TupleLayout) -> Self {
        self.tuple_layout = tuple_layout;
        self
    }

    /// Set the comma style for multi-line tuples.
    pub const fn with_multiline_comma(mut self, multiline_comma: MultilineComma) -> Self {
        self.multiline_comma = multiline_comma;
        self
    }

    /// Set the number of spaces per indentation level.
    pub const fn with_indent_width(mut self, indent_width: usize) -> Self {
        self.indent_width = indent_width;
        self
    }

    /// Set whether `Constructor(...)` and `@elem(...)` arguments follow `tuple_layout`.
    pub const fn with_expand_calls(mut self, expand_calls: bool) -> Self {
        self.expand_calls = expand_calls;
        self
    }
}

/// Render a root [`Scope`] into top-level cotomet document text (no enclosing braces)
/// using [`PrintOptions::default()`].
///
/// An empty [`Scope`] produces `""`. Each binding is emitted on its own line:
/// [`Member::Scope`] as a 2-space indented `name { ... }` block (or `name {}`),
/// and [`Member::Value`] as `key: <value>`.
pub fn print_scope(scope: &Scope) -> String {
    print_scope_with_options(scope, &PrintOptions::default())
}

/// Render a root [`Scope`] into top-level cotomet document text using `options`.
pub fn print_scope_with_options(scope: &Scope, options: &PrintOptions) -> String {
    let mut out = String::new();
    write_bindings(scope.bindings(), 0, options, &mut out);
    out
}

/// Render [`Bindings`] as scope lines at indentation depth `indent` (2 spaces per level)
/// using [`PrintOptions::default()`].
///
/// [`Member::Scope`] entries render as `name { ... }` blocks recursively;
/// [`Member::Value`] entries render as `key: <value>`.
pub fn print_bindings(bindings: &Bindings, indent: usize) -> String {
    print_bindings_with_options(bindings, indent, &PrintOptions::default())
}

/// Render [`Bindings`] as scope lines at indentation depth `indent` using `options`.
pub fn print_bindings_with_options(
    bindings: &Bindings,
    indent: usize,
    options: &PrintOptions,
) -> String {
    let mut out = String::new();
    write_bindings(bindings, indent, options, &mut out);
    out
}

/// Render a single `(key, member)` entry in a scope context at indentation depth `indent`
/// (including leading indentation on the first line) using [`PrintOptions::default()`].
///
/// [`Member::Scope`] renders as `<indent>name { ... }` (or `<indent>name {}`);
/// [`Member::Value`] renders as `<indent>key: <value>`.
pub fn print_scope_entry(key: &str, member: &Member, indent: usize) -> String {
    print_scope_entry_with_options(key, member, indent, &PrintOptions::default())
}

/// Render a single `(key, member)` entry in a scope context at indentation depth `indent`
/// using `options`.
pub fn print_scope_entry_with_options(
    key: &str,
    member: &Member,
    indent: usize,
    options: &PrintOptions,
) -> String {
    let mut out = String::new();
    write_scope_entry(key, member, indent, options, &mut out);
    out
}

/// Render a `name { ... }` scope block at `indent` relative to the enclosing line
/// using [`PrintOptions::default()`].
///
/// The opening `name {` has no leading indentation, interior entries are indented
/// by `indent + 1`, and the closing `}` is indented by `indent`. An empty `scope`
/// renders as `name {}`.
pub fn print_scope_block(name: &str, scope: &Scope, indent: usize) -> String {
    print_scope_block_with_options(name, scope, indent, &PrintOptions::default())
}

/// Render a `name { ... }` scope block at `indent` relative to the enclosing line
/// using `options`.
pub fn print_scope_block_with_options(
    name: &str,
    scope: &Scope,
    indent: usize,
    options: &PrintOptions,
) -> String {
    let mut out = String::new();
    write_scope_block(name, scope, indent, options, &mut out);
    out
}

/// Render a closed [`Value`] into cotomet data text using [`PrintOptions::default()`].
///
/// Tuples render as `( ... )` (with `()` for an empty tuple), scalars via
/// [`tomet_spelling::write_scalar`], constructors as `name( ... )`, embedded elements as
/// `tomet-printer` writes them, and content as a `|` run.
pub fn print_value(value: &Value) -> String {
    print_value_with_options(value, 0, &PrintOptions::default())
}

/// Render a closed [`Value`] into cotomet data text at indentation depth `indent`
/// using `options`.
pub fn print_value_with_options(value: &Value, indent: usize, options: &PrintOptions) -> String {
    let mut out = String::new();
    write_value(value, indent, options, &mut out);
    out
}

/// Render a closed [`Value`] as the rest of a line that already holds `line` (the text before
/// the value on its line, such as `  note: `), at indentation depth `indent`, using `options`.
///
/// The value ends its line: content is a `|` run whose later markers stand in the column of the
/// first, and a tuple's width limit counts what `line` already holds.
pub fn print_value_continuing(
    line: &str,
    value: &Value,
    indent: usize,
    options: &PrintOptions,
) -> String {
    let mut out = line.to_string();
    write_value(value, indent, options, &mut out);
    out.split_off(line.len())
}

/// Render a closed [`Value`] where more may follow it on its line (a `,`, a `)`, a comment):
/// tuples inline, and content as `[...]`, since a `|` run would take the rest of the line.
pub fn print_inline_value(value: &Value) -> String {
    let mut out = String::new();
    write_inline_value(value, &mut out);
    out
}

fn push_indent(indent: usize, indent_width: usize, out: &mut String) {
    for _ in 0..(indent * indent_width) {
        out.push(' ');
    }
}

fn write_bindings(bindings: &Bindings, indent: usize, options: &PrintOptions, out: &mut String) {
    for (i, (name, member)) in bindings.entries().enumerate() {
        if i > 0 {
            out.push('\n');
        }
        write_scope_entry(name, member, indent, options, out);
    }
}

fn write_scope_entry(
    key: &str,
    member: &Member,
    indent: usize,
    options: &PrintOptions,
    out: &mut String,
) {
    push_indent(indent, options.indent_width, out);
    match member {
        Member::Scope(scope) => write_scope_block(key, scope, indent, options, out),
        Member::Value(value) => {
            write_key(key, out);
            out.push_str(": ");
            write_value(value, indent, options, out);
        }
    }
}

fn write_scope_block(
    name: &str,
    scope: &Scope,
    indent: usize,
    options: &PrintOptions,
    out: &mut String,
) {
    write_scope_head(name, out);
    if scope.is_empty() {
        out.push_str(" {}");
        return;
    }
    out.push_str(" {\n");
    write_bindings(scope.bindings(), indent + 1, options, out);
    out.push('\n');
    push_indent(indent, options.indent_width, out);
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

fn write_value(value: &Value, indent: usize, options: &PrintOptions, out: &mut String) {
    match value {
        Value::Tuple(tuple) => write_tuple_group(tuple, indent, options, out),
        Value::Scalar(s) => write_scalar(s, out),
        Value::Constructor(name, args) => {
            out.push_str(name);
            if options.expand_calls {
                write_tuple_group(args, indent, options, out);
            } else {
                out.push('(');
                write_inline_args(args, out);
                out.push(')');
            }
        }
        Value::Element(el) => write_element(el, indent, options, out),
        Value::Blocks(blocks) => write_pipe_run(blocks, out),
    }
}

/// An embedded element as `tomet-printer` writes it, except that with `expand_calls` its
/// `(args)`, when they are data, are laid out like a constructor's.
fn write_element(el: &Element, indent: usize, options: &PrintOptions, out: &mut String) {
    if options.expand_calls
        && let Some(args) = &el.data.args
        && let Ok(data_args) = Tuple::try_from(args.clone())
    {
        out.push('@');
        out.push_str(&el.name.to_string());
        write_tuple_group(&data_args, indent, options, out);
        out.push_str(&tomet_printer::element_tail_to_tmt(
            el,
            &PrinterConfig::default(),
        ));
    } else {
        write_tomet(&tomet_ast::Value::Element(Box::new(el.clone())), out);
    }
}

/// A Tomet value (an element, or content in a slot that does not end its line) as
/// `tomet-printer` writes it.
fn write_tomet(value: &tomet_ast::Value, out: &mut String) {
    out.push_str(&tomet_printer::value_to_tmt(
        value,
        &PrinterConfig::default(),
    ));
}

/// Content as a `|` run opening where `out` stands, the `|` of each later line in that column.
fn write_pipe_run(blocks: &[Block], out: &mut String) {
    let column = out
        .rsplit('\n')
        .next()
        .map_or(0, |line| line.chars().count());
    let text = tomet_printer::content_to_tmt(blocks, &PrinterConfig::default());
    let lines: Vec<&str> = text.lines().collect();
    out.push_str(&tomet_style::pipe_run(&lines, &" ".repeat(column)));
}

fn write_tuple_group(tuple: &Tuple, indent: usize, options: &PrintOptions, out: &mut String) {
    if tuple.is_empty() {
        out.push_str("()");
        return;
    }

    match options.tuple_layout {
        TupleLayout::Inline => {
            out.push('(');
            write_inline_args(tuple, out);
            out.push(')');
        }
        TupleLayout::Always => {
            write_multiline_tuple_group(tuple, indent, options, out);
        }
        TupleLayout::Auto {
            max_width,
            expand_nested,
        } => {
            let has_nested = tuple_has_nested(tuple, options.expand_calls);
            if expand_nested && has_nested {
                write_multiline_tuple_group(tuple, indent, options, out);
                return;
            }
            let mut inline = String::new();
            inline.push('(');
            write_inline_args(tuple, &mut inline);
            inline.push(')');

            let prefix_width = if out.is_empty() {
                indent * options.indent_width
            } else {
                out.rsplit('\n')
                    .next()
                    .map_or(0, TupleLayout::display_width)
            };
            let exceeds =
                inline.contains('\n') || prefix_width + TupleLayout::display_width(&inline) > max_width;
            if exceeds {
                write_multiline_tuple_group(tuple, indent, options, out);
            } else {
                out.push_str(&inline);
            }
        }
    }
}

/// Whether `value` makes the tuple holding it expand onto lines: a non-empty tuple, (with
/// `expand_calls`) a call or element with arguments, and content, which is written as a `|` run
/// and so must end its line.
fn value_is_nested_container(value: &Value, expand_calls: bool) -> bool {
    match value {
        Value::Tuple(t) => !t.is_empty(),
        Value::Constructor(_, args) => expand_calls && !args.is_empty(),
        Value::Element(el) => {
            expand_calls
                && el
                    .data
                    .args
                    .as_ref()
                    .is_some_and(|args| !args.is_empty())
        }
        Value::Blocks(_) => true,
        Value::Scalar(_) => false,
    }
}

fn tuple_has_nested(tuple: &Tuple, expand_calls: bool) -> bool {
    if tuple
        .items()
        .iter()
        .any(|item| value_is_nested_container(item, expand_calls))
    {
        return true;
    }
    tuple.bindings().entries().any(|(_, member)| match member {
        Member::Scope(_) => true,
        Member::Value(v) => value_is_nested_container(v, expand_calls),
    })
}

fn write_multiline_tuple_group(
    tuple: &Tuple,
    indent: usize,
    options: &PrintOptions,
    out: &mut String,
) {
    let total = tuple.items().len() + tuple.bindings().len();
    out.push_str("(\n");
    let mut idx = 0;
    for item in tuple.items() {
        push_indent(indent + 1, options.indent_width, out);
        write_value(item, indent + 1, options, out);
        if options.multiline_comma.trailing_for(idx, total) && !matches!(item, Value::Blocks(_)) {
            out.push(',');
        }
        out.push('\n');
        idx += 1;
    }
    for (key, member) in tuple.bindings().entries() {
        push_indent(indent + 1, options.indent_width, out);
        match member {
            Member::Scope(scope) => write_scope_block(key, scope, indent + 1, options, out),
            Member::Value(value) => {
                write_key(key, out);
                out.push_str(": ");
                write_value(value, indent + 1, options, out);
            }
        }
        let ends_in_run = matches!(member, Member::Value(Value::Blocks(_)));
        if options.multiline_comma.trailing_for(idx, total) && !ends_in_run {
            out.push(',');
        }
        out.push('\n');
        idx += 1;
    }
    push_indent(indent, options.indent_width, out);
    out.push(')');
}

fn write_inline_value(value: &Value, out: &mut String) {
    match value {
        Value::Tuple(tuple) => {
            out.push('(');
            write_inline_args(tuple, out);
            out.push(')');
        }
        Value::Scalar(s) => write_scalar(s, out),
        Value::Constructor(name, args) => {
            out.push_str(name);
            out.push('(');
            write_inline_args(args, out);
            out.push(')');
        }
        Value::Element(el) => write_tomet(&tomet_ast::Value::Element(el.clone()), out),
        Value::Blocks(blocks) => write_tomet(&tomet_ast::Value::Blocks(blocks.clone()), out),
    }
}

fn write_inline_args(tuple: &Tuple, out: &mut String) {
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
    fn print_value_preserves_nested_scopes_and_tuples() {
        let nested = tuple_map(&[("a.tmt", int(1)), ("sub", tuple_map(&[("x", int(2))]))]);
        assert_eq!(print_value(&nested), "(\n  \"a.tmt\": 1\n  sub: (x: 2)\n)");
        assert_eq!(
            print_value_with_options(&nested, 0, &PrintOptions::compact()),
            "(\"a.tmt\": 1, sub: (x: 2))"
        );
        assert_eq!(print_value(&Value::Tuple(Tuple::new())), "()");

        let printed = print_value(&nested);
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
        let printed_with_scope = print_value(&with_scope);
        assert_eq!(printed_with_scope, "(\n  1\n  b {\n    c: 2\n  }\n)");
        assert_eq!(
            print_value_with_options(&with_scope, 0, &PrintOptions::compact()),
            "(1, b { c: 2 })"
        );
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

    #[test]
    fn tuple_layout_always_expands_non_empty_tuples_and_keeps_empty_inline() {
        let doc = scope(vec![
            ("empty", Member::Value(Value::Tuple(Tuple::new()))),
            (
                "tags",
                Member::Value(Value::Tuple(Tuple::from_unnamed([text("a"), text("b")]))),
            ),
            (
                "closed",
                Member::Value(tuple_map(&[("x", int(1)), ("y", int(2))])),
            ),
            (
                "with_scope",
                Member::Value(Value::Tuple(
                    Tuple::try_from_parts(
                        [int(1)],
                        [(
                            "sub".to_string(),
                            Member::Scope(scope(vec![("k", Member::Value(int(2)))])),
                        )],
                    )
                    .unwrap(),
                )),
            ),
        ]);

        let opts = PrintOptions::default().with_tuple_layout(TupleLayout::Always);
        let printed = print_scope_with_options(&doc, &opts);
        assert_eq!(
            printed,
            "\
empty: ()
tags: (
  a
  b
)
closed: (
  x: 1
  y: 2
)
with_scope: (
  1
  sub {
    k: 2
  }
)"
        );
        assert_eq!(parse_cotomet_document(&printed).unwrap().body, doc);
    }

    #[test]
    fn tuple_layout_auto_expands_nested_and_long_lines_while_keeping_short_leaves_inline() {
        let doc = scope(vec![
            (
                "tags",
                Member::Value(Value::Tuple(Tuple::from_unnamed([text("a"), text("b")]))),
            ),
            (
                "hero_chips",
                Member::Value(Value::Tuple(Tuple::from_unnamed([
                    Value::Tuple(
                        Tuple::try_from_parts(
                            [text("status")],
                            [("label".to_string(), Member::Value(text("Status")))],
                        )
                        .unwrap(),
                    ),
                    Value::Tuple(
                        Tuple::try_from_parts(
                            [text("updated")],
                            [("format".to_string(), Member::Value(text("YYYY-MM-DD")))],
                        )
                        .unwrap(),
                    ),
                ]))),
            ),
            (
                "long_list",
                Member::Value(Value::Tuple(Tuple::from_unnamed([
                    text("alpha"),
                    text("beta"),
                    text("gamma"),
                    text("delta"),
                ]))),
            ),
        ]);

        let opts = PrintOptions::default().with_tuple_layout(TupleLayout::Auto {
            max_width: 35,
            expand_nested: true,
        });
        let printed = print_scope_with_options(&doc, &opts);
        assert_eq!(
            printed,
            "\
tags: (a, b)
hero_chips: (
  (status, label: Status)
  (updated, format: YYYY-MM-DD)
)
long_list: (
  alpha
  beta
  gamma
  delta
)"
        );
        assert_eq!(parse_cotomet_document(&printed).unwrap().body, doc);

        // With `expand_nested: false` and a wide max_width, nested tuples stay inline.
        let wide_no_nested = PrintOptions::default().with_tuple_layout(TupleLayout::Auto {
            max_width: 120,
            expand_nested: false,
        });
        assert_eq!(
            print_scope_with_options(&doc, &wide_no_nested),
            print_scope_with_options(&doc, &PrintOptions::compact())
        );
    }

    #[test]
    fn multiline_comma_and_expand_calls_options() {
        let call = Value::Constructor(
            "Icon".into(),
            Tuple::try_from_parts(
                [text("flame")],
                [("color".to_string(), Member::Value(text("#f97316")))],
            )
            .unwrap(),
        );
        let doc = scope(vec![("icon", Member::Value(call))]);

        // Default `expand_calls = false` keeps Constructor inline even under `TupleLayout::Always`.
        let no_calls = PrintOptions::default()
            .with_tuple_layout(TupleLayout::Always)
            .with_multiline_comma(MultilineComma::Always);
        assert_eq!(
            print_scope_with_options(&doc, &no_calls),
            "icon: Icon(flame, color: #f97316)"
        );

        // `expand_calls = true` expands Constructor arguments and applies `multiline_comma`.
        let with_calls = no_calls.with_expand_calls(true);
        let printed = print_scope_with_options(&doc, &with_calls);
        assert_eq!(
            printed,
            "\
icon: Icon(
  flame,
  color: #f97316,
)"
        );
        assert_eq!(parse_cotomet_document(&printed).unwrap().body, doc);

        // `MultilineComma::Between` omits the trailing comma.
        let between = with_calls.with_multiline_comma(MultilineComma::Between);
        assert_eq!(
            print_scope_with_options(&doc, &between),
            "\
icon: Icon(
  flame,
  color: #f97316
)"
        );
    }

    /// Prints the root scope `src` parses to, and checks that it is `src` again and reads back
    /// as the same scope.
    fn assert_prints_as_written(src: &str, options: &PrintOptions) {
        let doc = parse_cotomet_document(src).expect("parses").body;
        let printed = print_scope_with_options(&doc, options);
        assert_eq!(printed, src);
        assert_eq!(parse_cotomet_document(&printed).unwrap().body, doc);
    }

    #[test]
    fn content_is_written_as_a_pipe_run_in_the_column_it_opens_in() {
        let src = "note: | one line\n      | the same paragraph\n      |\n      | next paragraph";
        assert_prints_as_written(src, &PrintOptions::default());

        let bracketed =
            parse_cotomet_document("note: [ one line\n  the same paragraph\n\n  next paragraph ]")
                .unwrap()
                .body;
        assert_eq!(
            print_scope(&bracketed),
            src,
            "`[...]` and a `|` run are one tree"
        );
    }

    #[test]
    fn a_run_lines_up_under_a_key_of_any_script() {
        let src = "\"https://例え.example/\": (\n  title: 例\n  note: | 一行目\n        | 二行目 [x] | y, z\n)";
        assert_prints_as_written(src, &PrintOptions::default());
    }

    #[test]
    fn a_tuple_holding_content_is_laid_out_over_lines_and_no_comma_follows_a_run() {
        let options = PrintOptions::default().with_multiline_comma(MultilineComma::Always);
        let src = "page: (\n  title: T,\n  note: | prose\n  added: 2026,\n)";
        assert_prints_as_written(src, &options);
    }

    #[test]
    fn content_on_a_line_of_its_own_is_bracketed() {
        let doc = parse_cotomet_document("page: (title: T, note: [prose])")
            .unwrap()
            .body;
        assert_eq!(
            print_scope_with_options(&doc, &PrintOptions::compact()),
            "page: (title: T, note: [prose])"
        );
    }

    #[test]
    fn an_element_is_written_whole() {
        let src = "badge: @badge(new, tone: warm)[Fresh off the press]{since: 2026}";
        assert_prints_as_written(src, &PrintOptions::default());
    }

    #[test]
    fn an_element_lays_its_data_arguments_out_like_a_call_with_expand_calls() {
        let options = PrintOptions::default()
            .with_tuple_layout(TupleLayout::Always)
            .with_expand_calls(true);
        let src = "badge: @badge(\n  new\n  tone: warm\n)[Fresh]{since: 2026}#(b1)";
        assert_prints_as_written(src, &options);
    }
}
