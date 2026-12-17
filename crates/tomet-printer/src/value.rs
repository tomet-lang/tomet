//! Single-node renderers: a [`Value`], an element or hole standing in a value slot, and a
//! `::meta` declaration, written as `.tmt` text per a [`PrinterConfig`].
//!
//! A key and a string are spelled by `tomet-spelling`; this module decides where a value goes and
//! how a group reads, and writes the `[content]` of an embedded element through the printer's own
//! block renderer ([`render_content_blocks`]).

use crate::element::{render_interp, render_type_seat};
use crate::inline::render_content_blocks;
use tomet_ast::{Attribute, Bindings, EntryKey, Member, Scope, Tuple, Value};
use tomet_config::{FieldConfig, PrinterConfig};
use tomet_spelling::{key_text, scalar_spelling, scope_head_text};
use tomet_style::{ColonSpacing, GroupLayout, MultilineComma, ValueAlignment};
use tomet_tree::ValueExt;

/// What stands between the colon of an element's lone `target` argument and its value: a space
/// unless `element.<name>.no_space` (or `link_target_colon` for `link`) asks not to.
fn target_colon(element_name: Option<&str>, config: &PrinterConfig) -> &'static str {
    element_name
        .and_then(|name| config.format.element_target_colon(name))
        .unwrap_or(ColonSpacing::Spaced)
        .after_colon()
}

#[cfg(test)]
pub(crate) fn render_value(v: &Value) -> String {
    render_value_inner_with_config(v, &PrinterConfig::default())
}

/// Renders a value that sits *inside* another one.
pub(crate) fn render_nested(v: &Value, config: &PrinterConfig) -> String {
    render_value_inner_with_config(v, config)
}

/// Renders a value in a slot of its own.
#[deny(clippy::wildcard_enum_match_arm)]
pub(crate) fn render_value_inner_with_config(v: &Value, config: &PrinterConfig) -> String {
    match v {
        // As the parser reads it back: a text quoted where it has to be, `none` as `none`, a number
        // as written (formatting must not turn `1.10` into `1.1`).
        Value::Scalar(s) => scalar_spelling(s),
        Value::Tuple(tuple) => render_tuple(tuple, config),
        Value::Constructor(name, args) => {
            format!("{name}({})", render_args(args, None, config))
        }
        Value::Expr(interp) => render_interp(interp),
        Value::Element(el) => {
            let mut s = format!("@{}", el.name);
            if let Some(args) = &el.data.args {
                s.push_str(&format!("({})", render_args(args, Some(&el.name.name), config)));
            }
            s.push_str(&render_element_tail(el, config));
            s
        }
        Value::Hole(hole) => render_embedded_hole(hole, config),
        Value::TypeSlot(seat) => render_type_seat(seat),
        Value::Blocks(blocks) => format!("[{}]", render_content_blocks(blocks, config)),
    }
}

fn render_tuple(tuple: &Tuple, config: &PrinterConfig) -> String {
    if tuple.is_empty() {
        return "()".to_string();
    }
    if tuple_has_multiline_scope(tuple, config) {
        let lines = render_tuple_body_lines(tuple, 1, config);
        let mut out = String::from("(\n");
        for line in lines {
            out.push_str("  ");
            out.push_str(&line);
            out.push('\n');
        }
        out.push(')');
        return out;
    }
    let mut parts = Vec::with_capacity(tuple.len());
    for item in tuple.items() {
        parts.push(render_nested(item, config));
    }
    for (key, member) in tuple.bindings().entries() {
        parts.push(render_inline_binding(key, member, config));
    }
    format!("({})", parts.join(", "))
}

/// Whether `tuple` contains at least one [`Member::Scope`] whose rendered form spans multiple
/// lines.
pub(crate) fn tuple_has_multiline_scope(tuple: &Tuple, config: &PrinterConfig) -> bool {
    tuple.bindings().members().any(|member| match member {
        Member::Scope(scope) => scope_renders_multiline(scope, config),
        Member::Value(_) => false,
    })
}

pub(crate) fn scope_renders_multiline(scope: &Scope, config: &PrinterConfig) -> bool {
    scope.bindings().members().any(|member| match member {
        Member::Scope(sub) => scope_renders_multiline(sub, config),
        Member::Value(v) => render_nested(v, config).contains('\n'),
    })
}

fn render_scope_head(key: &EntryKey) -> String {
    match key {
        EntryKey::Name(name) => scope_head_text(name),
        EntryKey::TypeSlot(slot) => slot.to_string(),
    }
}

/// Renders a scope (`name { ... }` or `<$type> { ... }`) inline on a single line (or `head {}` when empty).
pub(crate) fn render_inline_scope(key: &EntryKey, scope: &Scope, config: &PrinterConfig) -> String {
    let head = render_scope_head(key);
    if scope.is_empty() {
        return format!("{head} {{}}");
    }
    let parts: Vec<String> = scope
        .entries()
        .map(|(k, m)| render_inline_binding(k, m, config))
        .collect();
    format!("{head} {{ {} }}", parts.join(", "))
}

/// Renders a scope (`name { ... }` or `<$type> { ... }`) at `indent` (relative to the enclosing line).
/// The opening `head {` has no leading indent; interior lines are indented by `indent + 1`,
/// and the closing `}` is indented by `indent`. An empty scope renders as `head {}`.
pub(crate) fn render_scope_block(
    key: &EntryKey,
    scope: &Scope,
    indent: usize,
    config: &PrinterConfig,
) -> String {
    let head = render_scope_head(key);
    if scope.is_empty() {
        return format!("{head} {{}}");
    }
    let lines = render_bindings_body_lines(scope.bindings(), indent + 1, config);
    let child_pad = "  ".repeat(indent + 1);
    let close_pad = "  ".repeat(indent);
    let mut out = format!("{head} {{\n");
    for line in lines {
        out.push_str(&child_pad);
        out.push_str(&line);
        out.push('\n');
    }
    out.push_str(&close_pad);
    out.push('}');
    out
}

fn render_tuple_body_lines(tuple: &Tuple, indent: usize, config: &PrinterConfig) -> Vec<String> {
    let mut lines = Vec::with_capacity(tuple.len());
    for item in tuple.items() {
        lines.push(render_nested(item, config));
    }
    lines.extend(render_bindings_body_lines(tuple.bindings(), indent, config));
    lines
}

fn render_bindings_body_lines(
    bindings: &Bindings,
    indent: usize,
    config: &PrinterConfig,
) -> Vec<String> {
    let mut lines = Vec::with_capacity(bindings.len());
    for (key, member) in bindings.entries() {
        match member {
            Member::Scope(scope) => {
                lines.push(render_scope_block(key, scope, indent, config));
            }
            Member::Value(v) => {
                lines.push(render_keyed_value(key, v, config));
            }
        }
    }
    lines
}

/// A hole sitting in a value slot: `<?matcher(args){value}>[content]`. The head is
/// inside the box and the content follows it; no `id` is printed, as for an element.
fn render_embedded_hole(hole: &tomet_ast::Hole, config: &PrinterConfig) -> String {
    let mut s = String::from("<?");
    if let Some(matcher) = &hole.matcher {
        s.push_str(&matcher.to_string());
    }
    if let Some(args) = &hole.data.args {
        s.push_str(&format!("({})", render_args(args, None, config)));
    }
    if let Some(group) = &hole.data.meta {
        s.push_str(&render_embedded_value(group, config));
    }
    s.push('>');
    if let Some(content) = hole.content.as_deref() {
        s.push('[');
        s.push_str(&render_content_blocks(content, config));
        s.push(']');
    }
    s
}

/// An element sitting in a value slot: its `head`, then
/// `(args)[content]{value}`. Neither `id` nor connects are printed; the
/// parser never puts one in a value slot.
/// What follows the `(args)` of an element standing in a value slot: its `[content]`, its
/// `{...}` group, its `#(id)` and its connects, where the parser reads them.
pub(crate) fn render_element_tail(el: &tomet_ast::Element, config: &PrinterConfig) -> String {
    let mut s = String::new();
    if let Some(content) = el.content.as_deref() {
        s.push('[');
        s.push_str(&render_content_blocks(content, config));
        s.push(']');
    }
    if let Some(group) = &el.data.meta {
        s.push_str(&render_embedded_value(group, config));
    }
    s.push_str(&crate::id::render_id(el.id.as_ref()));
    s.push_str(&crate::element::render_connects(&el.connects, config));
    s
}

/// A `{...}` group of an embedded node, its bindings in source order.
fn render_embedded_value(group: &Bindings, config: &PrinterConfig) -> String {
    let pairs: Vec<String> = group
        .entries()
        .map(|(k, m)| render_inline_binding(k, m, config))
        .collect();
    format!("{{{}}}", pairs.join(", "))
}

/// Renders the `(args)` of an element or declaration. A lone `target` entry is written
/// `target: value`; any other value is rendered by [`render_value_inner_with_config`], with a
/// `key: [...]` value written through the printer's block renderer, so
/// `@conflict(a: [multi-paragraph content], ...)` keeps everything past the first paragraph.
pub(crate) fn render_args(
    tuple: &Tuple,
    element_name: Option<&str>,
    config: &PrinterConfig,
) -> String {
    if tuple.len() == 1
        && let Some(val) = tuple.get("target")
    {
        let space = target_colon(element_name, config);
        return format!("target:{space}{}", render_nested(val, config));
    }
    if tuple_has_multiline_scope(tuple, config) {
        if tuple.len() == 1
            && tuple.items().is_empty()
            && let Some((key, Member::Scope(scope))) = tuple.bindings().nth(0)
        {
            return render_scope_block(key, scope, 0, config);
        }
        let lines = render_tuple_body_lines(tuple, 1, config);
        let mut out = String::from("\n");
        for line in lines {
            out.push_str("  ");
            out.push_str(&line);
            out.push('\n');
        }
        return out;
    }
    let mut parts = Vec::with_capacity(tuple.len());
    for item in tuple.items() {
        parts.push(render_nested(item, config));
    }
    for (key, member) in tuple.bindings().entries() {
        parts.push(render_inline_binding(key, member, config));
    }
    parts.join(", ")
}

fn render_keyed_value(key: &EntryKey, value: &Value, config: &PrinterConfig) -> String {
    let rendered = render_nested(value, config);
    match key {
        EntryKey::Name(name) => format!("{}: {rendered}", key_text(name)),
        EntryKey::TypeSlot(seat) => format!("{seat}: {rendered}"),
    }
}

fn render_inline_binding(key: &EntryKey, member: &Member, config: &PrinterConfig) -> String {
    match member {
        Member::Value(v) => render_keyed_value(key, v, config),
        Member::Scope(scope) => render_inline_scope(key, scope, config),
    }
}

fn render_meta_field_value(
    v: &Value,
    field_cfg: Option<&FieldConfig>,
    indent: usize,
    config: &PrinterConfig,
) -> String {
    if let Some(cfg) = field_cfg {
        if let Some(s) = v.as_str()
            && (cfg.format.as_deref() == Some("rfc3339")
                || cfg
                    .field_type
                    .as_deref()
                    .and_then(|ty| ty.parse::<tomet_type::Type>().ok())
                    .is_some_and(|ty| ty.kind() == tomet_type::Kind::Datetime))
            && let Some(rfc3339) = tomet_type::datetime::to_rfc3339(s, cfg.offset.as_deref())
        {
            return rfc3339;
        }
        if cfg.always_newline
            && let Value::Tuple(tuple) = v
            && tuple.has_no_bindings()
        {
            if tuple.is_empty() {
                return "[]".to_string();
            }
            let item_pad = "  ".repeat(indent + 1);
            let mut s = String::new();
            for item in tuple.unnamed() {
                s.push('\n');
                s.push_str(&item_pad);
                s.push_str("- ");
                s.push_str(&render_value_inner_with_config(item, config));
            }
            return s;
        }
    }
    if let Some(s) = v.as_str()
        && tomet_type::datetime::parse_datetime_parts(s).is_some()
    {
        return s.to_string();
    }
    render_value_inner_with_config(v, config)
}

enum MetaRow {
    Entry { key: String, value: String },
    BlockList { key: String, body: String },
    Scope { block: String },
    Positional { value: String },
}

impl MetaRow {
    fn key_if_aligned(&self) -> Option<&str> {
        match self {
            MetaRow::Entry { key, value } if !value.contains('\n') && !value.is_empty() => {
                Some(key.as_str())
            }
            _ => None,
        }
    }

    fn allows_comma(&self) -> bool {
        !matches!(self, MetaRow::BlockList { .. })
    }
}

fn render_meta_tuple_lines(
    tuple: &Tuple,
    field_prefix: Option<&str>,
    indent: usize,
    config: &PrinterConfig,
) -> Vec<String> {
    let mut rows: Vec<MetaRow> = tuple
        .items()
        .iter()
        .map(|v| MetaRow::Positional {
            value: render_value_inner_with_config(v, config),
        })
        .collect();
    rows.extend(meta_binding_rows(tuple.bindings(), field_prefix, indent, config));
    format_meta_rows(rows, config)
}

fn render_meta_bindings_lines(
    bindings: &Bindings,
    field_prefix: Option<&str>,
    indent: usize,
    config: &PrinterConfig,
) -> Vec<String> {
    let rows = meta_binding_rows(bindings, field_prefix, indent, config);
    format_meta_rows(rows, config)
}

fn meta_binding_rows(
    bindings: &Bindings,
    field_prefix: Option<&str>,
    indent: usize,
    config: &PrinterConfig,
) -> Vec<MetaRow> {
    bindings
        .entries()
        .map(|(key, member)| match (key, member) {
            (EntryKey::Name(k), Member::Scope(scope)) => {
                let child_path = match field_prefix {
                    Some(prefix) => format!("{prefix}.{k}"),
                    None => k.to_string(),
                };
                if scope.is_empty() {
                    MetaRow::Scope {
                        block: format!("{} {{}}", scope_head_text(k)),
                    }
                } else {
                    let inner_lines = render_meta_bindings_lines(
                        scope.bindings(),
                        Some(&child_path),
                        indent + 1,
                        config,
                    );
                    let child_pad = "  ".repeat(indent + 1);
                    let close_pad = "  ".repeat(indent);
                    let mut block = format!("{} {{\n", scope_head_text(k));
                    for line in inner_lines {
                        block.push_str(&child_pad);
                        block.push_str(&line);
                        block.push('\n');
                    }
                    block.push_str(&close_pad);
                    block.push('}');
                    MetaRow::Scope { block }
                }
            }
            (EntryKey::Name(k), Member::Value(v)) => {
                let child_path = match field_prefix {
                    Some(prefix) => format!("{prefix}.{k}"),
                    None => k.to_string(),
                };
                let val_str = render_meta_field_value(
                    v,
                    config.meta.fields.get(&child_path),
                    indent,
                    config,
                );
                if val_str.starts_with('\n') {
                    MetaRow::BlockList {
                        key: key_text(k),
                        body: val_str,
                    }
                } else {
                    MetaRow::Entry {
                        key: key_text(k),
                        value: val_str,
                    }
                }
            }
            (EntryKey::TypeSlot(seat), Member::Value(v)) => MetaRow::Entry {
                key: seat.to_string(),
                value: render_value_inner_with_config(v, config),
            },
            (EntryKey::TypeSlot(_), Member::Scope(scope)) => MetaRow::Scope {
                block: render_scope_block(key, scope, indent, config),
            },
        })
        .collect()
}

fn format_meta_rows(rows: Vec<MetaRow>, config: &PrinterConfig) -> Vec<String> {
    let alignment = config.format.tuple_align_values.then(|| ValueAlignment {
        widest_key: config.format.max_key_width(),
    });
    let comma = config
        .format
        .tuple_multiline_comma
        .unwrap_or(MultilineComma::Never);

    rows.iter()
        .enumerate()
        .map(|(i, row)| {
            let suffix = if row.allows_comma() && comma.trailing_for(i, rows.len()) {
                ","
            } else {
                ""
            };
            match row {
                MetaRow::Entry { key, value } => {
                    let pad = match alignment {
                        Some(alignment) if row.key_if_aligned().is_some() => {
                            let forward = rows[i..].iter().map_while(MetaRow::key_if_aligned);
                            let backward =
                                rows[..i].iter().rev().map_while(MetaRow::key_if_aligned);
                            let column = alignment.column(forward.chain(backward));
                            alignment.padding(key, column)
                        }
                        _ if value.is_empty() => 0,
                        _ => 1,
                    };
                    format!("{key}:{}{value}{suffix}", " ".repeat(pad))
                }
                MetaRow::BlockList { key, body } => format!("{key}:{body}"),
                MetaRow::Scope { block } => format!("{block}{suffix}"),
                MetaRow::Positional { value } => format!("{value}{suffix}"),
            }
        })
        .collect()
}

/// Renders a `::meta(...)` declaration per `config`'s meta format settings: with
/// `config.meta.field_layout` (`meta.always_newline`), one field per line with nested named
/// maps rendered as 2-space indented `name { ... }` scopes and per-field formatting rules:
///
/// ```text
/// ::meta(
///   title: T
///   ui {
///     theme: dark
///   }
///   tags:
///     - a
/// )
/// ```
///
/// else a single `::meta(k: v, ...)` line, and `::meta()` for a document with no field. The fields
/// are the declaration's `(args)`.
pub(crate) fn render_meta_declaration(declaration: &Attribute, config: &PrinterConfig) -> String {
    // As written: `::meta`, or `::std.meta`.
    let head = &format!("::{}", declaration.name);
    if config.meta.field_layout == Some(GroupLayout::OnePerLine)
        && let Some(Value::Tuple(tuple)) = tomet_semantics::data::attribute_entries(declaration)
        && !tuple.is_empty()
    {
        let lines = render_meta_tuple_lines(&tuple, None, 1, config);
        let mut out = format!("{head}(\n");
        for line in lines {
            out.push_str("  ");
            out.push_str(&line);
            out.push('\n');
        }
        out.push(')');
        return out;
    }

    let mut out = String::from(head);
    out.push('(');
    if let Some(args) = &declaration.args {
        out.push_str(&render_args(args, Some(&declaration.name.name), config));
    }
    out.push(')');
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use tomet_scalar::Scalar;

    fn render_value_inner(v: &Value) -> String {
        render_value_inner_with_config(v, &PrinterConfig::default())
    }

    fn map(entries: &[(&str, Value)]) -> Value {
        Value::Tuple(Tuple::from_named(
            entries.iter().map(|(k, v)| (k.to_string(), v.clone())),
        ))
    }

    #[test]
    fn a_nested_map_keeps_its_parens() {
        assert_eq!(
            render_value(&map(&[
                ("id", Value::Scalar(Scalar::Text("c1".into()))),
                ("m", map(&[("k", Value::Scalar(Scalar::Text("v".into())))]))
            ])),
            "(id: c1, m: (k: v))"
        );
    }

    #[test]
    fn a_map_inside_a_sequence_keeps_its_parens() {
        assert_eq!(
            render_value_inner(&Value::Tuple(Tuple::from_unnamed(vec![
                map(&[("k", Value::Scalar(Scalar::Int(1)))]),
                Value::Scalar(Scalar::Int(2)),
            ]))),
            "((k: 1), 2)"
        );
    }

    #[test]
    fn a_top_level_map_is_still_wrapped_once() {
        assert_eq!(
            render_value(&map(&[("a", Value::Scalar(Scalar::Int(1)))])),
            "(a: 1)"
        );
    }

    #[test]
    fn a_call_renders_as_name_and_parenthesized_args() {
        assert_eq!(
            render_value_inner(&Value::Constructor(
                "enum".into(),
                Tuple::from_unnamed(vec![Value::Scalar(Scalar::Text("card".into()))])
            )),
            "enum(card)"
        );
    }

    #[test]
    fn render_value_inner_quotes_strings_needing_it() {
        assert_eq!(
            render_value_inner(&Value::Scalar(Scalar::Text("plain".to_string()))),
            "plain"
        );
        assert_eq!(
            render_value_inner(&Value::Scalar(Scalar::Text("has space".to_string()))),
            "\"has space\""
        );
        assert_eq!(render_value_inner(&Value::Scalar(Scalar::None)), "none");
        assert_eq!(
            render_value_inner(&Value::Scalar(Scalar::Float(f64::NAN))),
            "float(nan)"
        );
        assert_eq!(render_value_inner(&Value::Scalar(Scalar::Auto)), "auto");
    }

    #[test]
    fn render_args_handles_target() {
        let cfg = PrinterConfig::default();
        let reference = Tuple::from_named([(
            "target".to_string(),
            Value::Scalar(Scalar::Text("ref:name".to_string())),
        )]);
        assert_eq!(
            render_args(&reference, Some("link"), &cfg),
            "target: \"ref:name\""
        );

        let cfg_no_space = PrinterConfig {
            format: tomet_config::FormatConfig {
                link_target_colon: Some(tomet_style::ColonSpacing::Tight),
                ..Default::default()
            },
            ..Default::default()
        };
        assert_eq!(
            render_args(&reference, Some("link"), &cfg_no_space),
            "target:\"ref:name\""
        );
    }

    #[test]
    fn render_meta_declaration_single_line_by_default() {
        let mut el = tomet_tree::attribute_new("meta");
        el.args = Some(Tuple::from_named([(
            "id".to_string(),
            Value::Scalar(Scalar::Text("doc-12345678".to_string())),
        )]));
        let cfg = PrinterConfig::default();
        assert_eq!(
            render_meta_declaration(&el, &cfg),
            "::meta(id: doc-12345678)"
        );
    }

    #[test]
    fn render_meta_declaration_multiline_with_a_config_that_asks_for_it() {
        let mut el = tomet_tree::attribute_new("meta");
        el.args = Some(Tuple::from_named([(
            "id".to_string(),
            Value::Scalar(Scalar::Text("doc-12345678".to_string())),
        )]));
        assert_eq!(
            render_meta_declaration(&el, &PrinterConfig::default()),
            "::meta(id: doc-12345678)"
        );
        let mut cfg = PrinterConfig::default();
        cfg.meta.field_layout = Some(tomet_style::GroupLayout::OnePerLine);
        assert_eq!(
            render_meta_declaration(&el, &cfg),
            "::meta(\n  id: doc-12345678\n)"
        );
    }

    #[test]
    fn render_meta_declaration_multiline_when_always_newline_configured() {
        let mut el = tomet_tree::attribute_new("meta");
        el.args = Some(Tuple::from_named([(
            "id".to_string(),
            Value::Scalar(Scalar::Text("doc-12345678".to_string())),
        )]));
        let cfg = PrinterConfig {
            meta: tomet_config::MetaConfig {
                field_layout: Some(tomet_style::GroupLayout::OnePerLine),
                ..Default::default()
            },
            ..Default::default()
        };
        assert_eq!(
            render_meta_declaration(&el, &cfg),
            "::meta(\n  id: doc-12345678\n)"
        );
    }

    #[test]
    fn the_fields_of_a_meta_are_aligned_when_values_are_to_be() {
        let text = |s: &str| Value::Scalar(Scalar::Text(s.to_string()));
        let mut el = tomet_tree::attribute_new("meta");
        el.args = Some(Tuple::from_named([
            ("id".to_string(), text("x")),
            ("title".to_string(), text("T")),
            (
                "tags".to_string(),
                Value::Tuple(Tuple::from_unnamed(vec![text("a"), text("b")])),
            ),
            ("kind".to_string(), text("k")),
            ("created".to_string(), text("c")),
        ]));
        let mut cfg = PrinterConfig::default();
        cfg.meta.field_layout = Some(tomet_style::GroupLayout::OnePerLine);
        cfg.meta.fields.insert(
            "tags".to_string(),
            tomet_config::FieldConfig {
                always_newline: true,
                ..Default::default()
            },
        );
        assert_eq!(
            render_meta_declaration(&el, &cfg),
            "::meta(\n  id: x\n  title: T\n  tags:\n    - a\n    - b\n  kind: k\n  created: c\n)"
        );
        // A field that runs over several lines ends a run: `tags` is not aligned with its
        // neighbours, and they are aligned among themselves.
        cfg.format.tuple_align_values = true;
        assert_eq!(
            render_meta_declaration(&el, &cfg),
            "::meta(\n  id:    x\n  title: T\n  tags:\n    - a\n    - b\n  kind:    k\n  created: c\n)"
        );
    }

    #[test]
    fn a_meta_field_wider_than_the_limit_is_left_out_of_the_alignment() {
        let text = |s: &str| Value::Scalar(Scalar::Text(s.to_string()));
        let mut el = tomet_tree::attribute_new("meta");
        el.args = Some(Tuple::from_named([
            ("id".to_string(), text("x")),
            ("a_field_that_is_far_too_long".to_string(), text("y")),
            ("kind".to_string(), text("k")),
        ]));
        let mut cfg = PrinterConfig::default();
        cfg.meta.field_layout = Some(tomet_style::GroupLayout::OnePerLine);
        cfg.format.tuple_align_values = true;
        assert_eq!(
            render_meta_declaration(&el, &cfg),
            "::meta(\n  id:   x\n  a_field_that_is_far_too_long: y\n  kind: k\n)"
        );
    }

    #[test]
    fn a_meta_with_no_field_is_printed_empty_whatever_the_config_asks() {
        let el = tomet_tree::attribute_new("meta");
        let mut cfg = PrinterConfig::default();
        assert_eq!(render_meta_declaration(&el, &cfg), "::meta()");
        cfg.meta.field_layout = Some(tomet_style::GroupLayout::OnePerLine);
        assert_eq!(render_meta_declaration(&el, &cfg), "::meta()");

        let mut empty = tomet_tree::attribute_new("meta");
        empty.args = Some(Tuple::new());
        assert_eq!(render_meta_declaration(&empty, &cfg), "::meta()");
    }

    #[test]
    fn the_fields_of_a_meta_keep_their_per_field_rules_on_separate_lines() {
        let mut el = tomet_tree::attribute_new("meta");
        el.args = Some(Tuple::from_named([
            (
                "title".to_string(),
                Value::Scalar(Scalar::Text("T".to_string())),
            ),
            (
                "tags".to_string(),
                Value::Tuple(Tuple::from_unnamed(vec![
                    Value::Scalar(Scalar::Text("a".to_string())),
                    Value::Scalar(Scalar::Text("b".to_string())),
                ])),
            ),
        ]));
        let mut cfg = PrinterConfig::default();
        cfg.meta.field_layout = Some(tomet_style::GroupLayout::OnePerLine);
        cfg.meta.fields.insert(
            "tags".to_string(),
            tomet_config::FieldConfig {
                always_newline: true,
                ..Default::default()
            },
        );
        assert_eq!(
            render_meta_declaration(&el, &cfg),
            "::meta(\n  title: T\n  tags:\n    - a\n    - b\n)"
        );
        // Without the layout asked for, the same fields are one line.
        assert_eq!(
            render_meta_declaration(&el, &PrinterConfig::default()),
            "::meta(title: T, tags: (a, b))"
        );
    }

    #[test]
    fn render_meta_declaration_quotes_keys_that_are_not_identifiers() {
        let mut el = tomet_tree::attribute_new("meta");
        el.args = Some(Tuple::from_named([
            ("plain.key".to_string(), Value::Scalar(Scalar::Int(1))),
            ("tmtroot/a b.tmt".to_string(), Value::Scalar(Scalar::Int(2))),
        ]));
        let cfg = PrinterConfig {
            meta: tomet_config::MetaConfig {
                field_layout: Some(tomet_style::GroupLayout::OnePerLine),
                ..Default::default()
            },
            ..Default::default()
        };
        assert_eq!(
            render_meta_declaration(&el, &cfg),
            "::meta(\n  \"plain.key\": 1\n  \"tmtroot/a b.tmt\": 2\n)"
        );
    }

    #[test]
    fn render_meta_declaration_honors_multiline_comma_and_guards_block_lists() {
        let text = |s: &str| Value::Scalar(Scalar::Text(s.to_string()));
        let mut el = tomet_tree::attribute_new("meta");
        el.args = Some(Tuple::from_named([
            ("id".to_string(), text("x")),
            ("title".to_string(), text("T")),
        ]));

        let mut cfg = PrinterConfig::default();
        cfg.meta.field_layout = Some(tomet_style::GroupLayout::OnePerLine);
        cfg.format.tuple_align_values = true;

        cfg.format.tuple_multiline_comma = Some(tomet_style::MultilineComma::Never);
        assert_eq!(
            render_meta_declaration(&el, &cfg),
            "::meta(\n  id:    x\n  title: T\n)"
        );

        cfg.format.tuple_multiline_comma = Some(tomet_style::MultilineComma::Between);
        assert_eq!(
            render_meta_declaration(&el, &cfg),
            "::meta(\n  id:    x,\n  title: T\n)"
        );

        cfg.format.tuple_multiline_comma = Some(tomet_style::MultilineComma::Always);
        assert_eq!(
            render_meta_declaration(&el, &cfg),
            "::meta(\n  id:    x,\n  title: T,\n)"
        );

        // With an `always_newline` block list field (`- item`), commas are added only to normal
        // lines and never appended onto `- item` lines.
        el.args = Some(Tuple::from_named([
            ("id".to_string(), text("x")),
            (
                "tags".to_string(),
                Value::Tuple(Tuple::from_unnamed(vec![text("a"), text("b")])),
            ),
            ("kind".to_string(), text("k")),
        ]));
        cfg.meta.fields.insert(
            "tags".to_string(),
            tomet_config::FieldConfig {
                always_newline: true,
                ..Default::default()
            },
        );
        assert_eq!(
            render_meta_declaration(&el, &cfg),
            "::meta(\n  id: x,\n  tags:\n    - a\n    - b\n  kind: k,\n)"
        );
    }

    #[test]
    fn render_meta_declaration_emits_scopes_for_nested_scopes_when_multiline() {
        let text = |s: &str| Value::Scalar(Scalar::Text(s.to_string()));
        let scope = |entries: Vec<(&str, Member)>| {
            Scope::from_entries(entries.into_iter().map(|(k, m)| (EntryKey::from(k), m)))
        };
        let mut el = tomet_tree::attribute_new("meta");
        el.args = Some(
            Tuple::try_from_bindings([
                (EntryKey::from("id"), Member::Value(text("doc-1"))),
                (EntryKey::from("title"), Member::Value(text("Guide"))),
                (
                    EntryKey::from("ui"),
                    Member::Scope(scope(vec![
                        ("theme", Member::Value(text("dark"))),
                        ("compact", Member::Value(Value::Scalar(Scalar::Bool(true)))),
                        (
                            "colors",
                            Member::Scope(scope(vec![
                                ("bg", Member::Value(text("black"))),
                                ("fg", Member::Value(text("white"))),
                            ])),
                        ),
                    ])),
                ),
                (
                    EntryKey::from("closed"),
                    Member::Value(map(&[("k", Value::Scalar(Scalar::Int(2)))])),
                ),
                (EntryKey::from("empty"), Member::Value(Value::Tuple(Tuple::new()))),
                (
                    EntryKey::from("a.tmt"),
                    Member::Scope(scope(vec![(
                        "ok",
                        Member::Value(Value::Scalar(Scalar::Bool(true))),
                    )])),
                ),
                (
                    EntryKey::from("1.0"),
                    Member::Scope(scope(vec![(
                        "v",
                        Member::Value(Value::Scalar(Scalar::Int(1))),
                    )])),
                ),
            ])
            .unwrap(),
        );

        // Single-line by default preserves `name { ... }` for scopes and `closed: (...)` for tuples.
        let single = render_meta_declaration(&el, &PrinterConfig::default());
        assert_eq!(
            single,
            "::meta(id: doc-1, title: Guide, ui { theme: dark, compact: true, colors { bg: black, fg: white } }, closed: (k: 2), empty: (), \"a.tmt\" { ok: true }, \"1.0\" { v: 1 })"
        );
        let reparsed_single = tomet_ast_parser::parse_document(&format!("{single}\n")).unwrap();
        assert_eq!(reparsed_single.header[0].args, el.args);

        // Multiline `OnePerLine` emits 2-space indented `name { ... }` scopes and aligns/commas runs.
        let mut cfg = PrinterConfig::default();
        cfg.meta.field_layout = Some(tomet_style::GroupLayout::OnePerLine);
        cfg.format.tuple_align_values = true;
        cfg.format.tuple_multiline_comma = Some(tomet_style::MultilineComma::Between);

        let multi = render_meta_declaration(&el, &cfg);
        assert_eq!(
            multi,
            "\
::meta(
  id:    doc-1,
  title: Guide,
  ui {
    theme:   dark,
    compact: true,
    colors {
      bg: black,
      fg: white
    }
  },
  closed: (k: 2),
  empty:  (),
  \"a.tmt\" {
    ok: true
  },
  \"1.0\" {
    v: 1
  }
)"
        );

        let reparsed = tomet_ast_parser::parse_document(&format!("{multi}\n")).unwrap();
        assert_eq!(reparsed.header[0].args, el.args);
    }

    #[test]
    fn multiline_nested_scope_in_tuple_and_args_emits_scope_and_roundtrips() {
        let blocks = Value::Blocks(vec![
            tomet_ast::Block::Paragraph(tomet_ast::Paragraph::new(
                vec![tomet_ast::Inline::Text("line one".into())],
                tomet_span::Span::dummy(),
            )),
            tomet_ast::Block::Paragraph(tomet_ast::Paragraph::new(
                vec![tomet_ast::Inline::Text("line two".into())],
                tomet_span::Span::dummy(),
            )),
        ]);

        let opts_scope = Scope::from_entries([
            (
                EntryKey::from("title"),
                Member::Value(Value::Scalar(Scalar::Text("Hi".into()))),
            ),
            (EntryKey::from("body"), Member::Value(blocks)),
        ]);
        let args_tuple = Tuple::try_from_bindings([
            (
                EntryKey::from("id"),
                Member::Value(Value::Scalar(Scalar::Text("c1".into()))),
            ),
            (EntryKey::from("opts"), Member::Scope(opts_scope)),
        ])
        .unwrap();
        let outer = Value::Tuple(args_tuple.clone());

        let rendered_tuple = render_value(&outer);
        assert_eq!(
            rendered_tuple,
            "(\n  id: c1\n  opts {\n    title: Hi\n    body: [line one\n\nline two\n]\n  }\n)"
        );

        let mut el = tomet_tree::element_new(tomet_ast::Name::bare("card"));
        el.placement = tomet_ast::Placement::Block;
        el.data.args = Some(args_tuple);
        let doc = tomet_ast::Document::new(
            Vec::new(),
            vec![tomet_ast::Block::Element(el)],
            tomet_span::Span::dummy(),
        );
        let printed = crate::document_to_tmt(&doc);
        assert_eq!(
            printed,
            "@card(\n  id: c1\n  opts {\n    title: Hi\n    body: [line one\n\nline two\n]\n  }\n)\n"
        );
        let reparsed = tomet_ast_parser::parse_document(&printed).unwrap();
        assert_eq!(reparsed.body, doc.body);
    }
}
