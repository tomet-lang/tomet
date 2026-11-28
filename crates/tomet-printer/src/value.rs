//! Single-node renderers: a [`Value`], an element or hole standing in a value slot, and a
//! `::meta` declaration, written as `.tmt` text per a [`PrinterConfig`].
//!
//! A key and a string are spelled by `tomet-spelling`; this module decides where a value goes and
//! how a group reads, and writes the `[content]` of an embedded element through the printer's own
//! block renderer ([`render_content_blocks`]).

use crate::element::{render_element_value, render_interp, render_type_seat};
use crate::inline::render_content_blocks;
use tomet_ast::{Block, Declaration, Entry, Group, Tuple, Value};
use tomet_config::{FieldConfig, PrinterConfig};
use tomet_spelling::{key_text, scalar_spelling};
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
        Value::Call(name, args) => {
            format!("{name}({})", render_args(args, None, config))
        }
        Value::Interp(interp) => render_interp(interp),
        Value::Element(el) => render_embedded(
            &el.name.name,
            format!("@{}", el.name),
            &el.data,
            el.content.as_deref(),
            config,
        ),
        Value::Hole(hole) => render_embedded_hole(hole, config),
        Value::TypeSeat(seat) => render_type_seat(seat),
        Value::Blocks(blocks) => format!("[{}]", render_content_blocks(blocks, config)),
    }
}

fn render_tuple(tuple: &Tuple, config: &PrinterConfig) -> String {
    if tuple.is_empty() {
        return "()".to_string();
    }
    let mut parts = Vec::new();
    for entry in tuple.entries() {
        parts.push(render_entry(entry, config));
    }
    format!("({})", parts.join(", "))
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
    if let Some(group) = &hole.data.value {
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
fn render_embedded(
    element_name: &str,
    head: String,
    data: &tomet_ast::Data,
    content: Option<&[Block]>,
    config: &PrinterConfig,
) -> String {
    let mut s = match &data.args {
        Some(args) => format!("{head}({})", render_args(args, Some(element_name), config)),
        None => head,
    };
    if let Some(content) = content {
        s.push('[');
        s.push_str(&render_content_blocks(content, config));
        s.push(']');
    }
    if let Some(group) = &data.value {
        s.push_str(&render_embedded_value(group, config));
    }
    s
}

/// A `{...}` group of an embedded node, its entries in source order.
#[deny(clippy::wildcard_enum_match_arm)]
fn render_embedded_value(group: &Group, config: &PrinterConfig) -> String {
    let Group(entries) = group;
    let mut s = String::from('{');
    for (i, entry) in entries.iter().enumerate() {
        if i > 0 {
            s.push_str(", ");
        }
        match entry {
            Entry::Pair(k, v) => {
                s.push_str(&format!("{}: {}", key_text(k), render_nested(v, config)))
            }
            Entry::Element(nested) => {
                let nested = Value::Element(Box::new(nested.clone()));
                s.push_str(&render_nested(&nested, config));
            }
            Entry::Hole(nested) => {
                let nested = Value::Hole(Box::new(nested.clone()));
                s.push_str(&render_nested(&nested, config));
            }
        }
    }
    s.push('}');
    s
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
    let mut parts = Vec::new();
    for entry in tuple.entries() {
        parts.push(render_entry(entry, config));
    }
    parts.join(", ")
}

/// One entry of a tuple as it is written: `value`, `name: value`, or `<$type>: value`.
fn render_entry(entry: &tomet_ast::TupleEntry, config: &PrinterConfig) -> String {
    let value = render_nested(entry.value(), config);
    match entry.key() {
        None => value,
        Some(tomet_ast::EntryKey::Name(name)) => format!("{}: {value}", key_text(name)),
        Some(tomet_ast::EntryKey::TypeSeat(seat)) => format!("{seat}: {value}"),
    }
}

fn render_meta_field_value(
    v: &Value,
    field_cfg: Option<&FieldConfig>,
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
            && tuple.has_no_named()
        {
            if tuple.is_empty() {
                return "[]".to_string();
            }
            let mut s = String::new();
            for item in tuple.unnamed() {
                s.push_str("\n    - ");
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

/// Renders a `::meta(...)` declaration per `config`'s meta format settings: with
/// `config.meta.field_layout` (`meta.always_newline`), one field per line with the per-field formatting rules
///
/// ```text
/// ::meta(
///   title: T
///   tags:
///     - a
/// )
/// ```
///
/// else a single `::meta(k: v, ...)` line, and `::meta()` for a document with no field. The fields
/// are the declaration's `(args)`; `{...}` is no part of `::meta`, but a declaration that has one
/// (`tomet check` reports it) is printed with it rather than losing it.
pub(crate) fn render_meta_declaration(declaration: &Declaration, config: &PrinterConfig) -> String {
    // As written: `::meta`, or `::std.meta`.
    let head = &format!("::{}", declaration.name);
    if config.meta.field_layout == Some(GroupLayout::OnePerLine)
        && declaration.data.value.is_none()
        && let Some(Value::Tuple(tuple)) = tomet_semantics::data::declaration_entries(declaration)
        && !tuple.is_empty()
    {
        let rows: Vec<(String, String)> = tuple
            .named()
            .map(|(k, v)| {
                let val_str = render_meta_field_value(v, config.meta.fields.get(k), config);
                (key_text(k), val_str)
            })
            .collect();
        // A value that runs over several lines, or is empty, has nothing on the line to align.
        let on_the_line = |value: &str| !(value.starts_with('\n') || value.is_empty());
        let alignment = config.format.map_align_values.then(|| ValueAlignment {
            widest_key: config.format.max_key_width(),
        });
        let comma = config
            .format
            .map_multiline_comma
            .unwrap_or(MultilineComma::Never);
        let has_block_list_row = rows.iter().any(|(_, value)| value.starts_with('\n'));
        let entries: Vec<String> = rows
            .iter()
            .enumerate()
            .map(|(i, (key, value))| {
                let pad = match alignment {
                    // The run of rows this one is in: those around it whose value is on the line.
                    Some(alignment) if on_the_line(value) => {
                        let forward = rows[i..].iter().take_while(|(_, value)| on_the_line(value));
                        let backward = rows[..i]
                            .iter()
                            .rev()
                            .take_while(|(_, value)| on_the_line(value));
                        let column =
                            alignment.column(forward.chain(backward).map(|(key, _)| key.as_str()));
                        alignment.padding(key, column)
                    }
                    None if on_the_line(value) => 1,
                    _ => 0,
                };
                let suffix = if has_block_list_row
                    && !value.starts_with('\n')
                    && comma.trailing_for(i, rows.len())
                {
                    ","
                } else {
                    ""
                };
                format!("{key}:{}{value}{suffix}", " ".repeat(pad))
            })
            .collect();
        let rendered = if has_block_list_row {
            GroupLayout::OnePerLine.render(&entries, "")
        } else {
            GroupLayout::OnePerLine.render_with_comma(&entries, "", comma)
        };
        return format!("{head}{rendered}");
    }

    let mut out = String::from(head);
    out.push('(');
    if let Some(args) = &declaration.data.args {
        out.push_str(&render_args(args, Some(&declaration.name.name), config));
    }
    out.push(')');
    if let Some(group) = &declaration.data.value {
        out.push_str(&render_element_value(group, config));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use tomet_ast::Group;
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
            render_value_inner(&Value::Call(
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
        let mut el = tomet_tree::declaration_new("meta");
        el.data.args = Some(Tuple::from_named([(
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
        let mut el = tomet_tree::declaration_new("meta");
        el.data.args = Some(Tuple::from_named([(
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
        let mut el = tomet_tree::declaration_new("meta");
        el.data.args = Some(Tuple::from_named([(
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
        let mut el = tomet_tree::declaration_new("meta");
        el.data.args = Some(Tuple::from_named([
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
        cfg.format.map_align_values = true;
        assert_eq!(
            render_meta_declaration(&el, &cfg),
            "::meta(\n  id:    x\n  title: T\n  tags:\n    - a\n    - b\n  kind:    k\n  created: c\n)"
        );
    }

    #[test]
    fn a_meta_field_wider_than_the_limit_is_left_out_of_the_alignment() {
        let text = |s: &str| Value::Scalar(Scalar::Text(s.to_string()));
        let mut el = tomet_tree::declaration_new("meta");
        el.data.args = Some(Tuple::from_named([
            ("id".to_string(), text("x")),
            ("a_field_that_is_far_too_long".to_string(), text("y")),
            ("kind".to_string(), text("k")),
        ]));
        let mut cfg = PrinterConfig::default();
        cfg.meta.field_layout = Some(tomet_style::GroupLayout::OnePerLine);
        cfg.format.map_align_values = true;
        assert_eq!(
            render_meta_declaration(&el, &cfg),
            "::meta(\n  id:   x\n  a_field_that_is_far_too_long: y\n  kind: k\n)"
        );
    }

    #[test]
    fn a_meta_with_no_field_is_printed_empty_whatever_the_config_asks() {
        let el = tomet_tree::declaration_new("meta");
        let mut cfg = PrinterConfig::default();
        assert_eq!(render_meta_declaration(&el, &cfg), "::meta()");
        cfg.meta.field_layout = Some(tomet_style::GroupLayout::OnePerLine);
        assert_eq!(render_meta_declaration(&el, &cfg), "::meta()");

        let mut empty = tomet_tree::declaration_new("meta");
        empty.data.args = Some(Tuple::new());
        assert_eq!(render_meta_declaration(&empty, &cfg), "::meta()");
    }

    #[test]
    fn the_fields_of_a_meta_keep_their_per_field_rules_on_separate_lines() {
        let mut el = tomet_tree::declaration_new("meta");
        el.data.args = Some(Tuple::from_named([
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
    fn a_brace_body_on_a_meta_is_printed_not_dropped() {
        let mut el = tomet_tree::declaration_new("meta");
        el.data.args = Some(Tuple::from_named([(
            "a".to_string(),
            Value::Scalar(Scalar::Int(1)),
        )]));
        el.data.value = Some(Group::from_map(Tuple::from_named([(
            "b".to_string(),
            Value::Scalar(Scalar::Int(2)),
        )])));
        let mut cfg = PrinterConfig::default();
        cfg.meta.field_layout = Some(tomet_style::GroupLayout::OnePerLine);
        assert_eq!(render_meta_declaration(&el, &cfg), "::meta(a: 1){ b: 2 }");
    }

    #[test]
    fn render_meta_declaration_quotes_keys_that_are_not_identifiers() {
        let mut el = tomet_tree::declaration_new("meta");
        el.data.args = Some(Tuple::from_named([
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
            "::meta(\n  plain.key: 1\n  \"tmtroot/a b.tmt\": 2\n)"
        );
    }

    #[test]
    fn render_meta_declaration_honors_multiline_comma_and_guards_block_lists() {
        let text = |s: &str| Value::Scalar(Scalar::Text(s.to_string()));
        let mut el = tomet_tree::declaration_new("meta");
        el.data.args = Some(Tuple::from_named([
            ("id".to_string(), text("x")),
            ("title".to_string(), text("T")),
        ]));

        let mut cfg = PrinterConfig::default();
        cfg.meta.field_layout = Some(tomet_style::GroupLayout::OnePerLine);
        cfg.format.map_align_values = true;

        cfg.format.map_multiline_comma = Some(tomet_style::MultilineComma::Never);
        assert_eq!(
            render_meta_declaration(&el, &cfg),
            "::meta(\n  id:    x\n  title: T\n)"
        );

        cfg.format.map_multiline_comma = Some(tomet_style::MultilineComma::Between);
        assert_eq!(
            render_meta_declaration(&el, &cfg),
            "::meta(\n  id:    x,\n  title: T\n)"
        );

        cfg.format.map_multiline_comma = Some(tomet_style::MultilineComma::Always);
        assert_eq!(
            render_meta_declaration(&el, &cfg),
            "::meta(\n  id:    x,\n  title: T,\n)"
        );

        // With an `always_newline` block list field (`- item`), commas are added only to normal
        // lines and never appended onto `- item` lines.
        el.data.args = Some(Tuple::from_named([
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
}
