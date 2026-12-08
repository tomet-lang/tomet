//! Metadata styling rules and per-field constraints ([`MetaConfig`], [`FieldConfig`]).

use super::parse_flag;
use std::collections::BTreeMap;
use tomet_ast::{Tuple, Value};
use tomet_spec_derive::Config;
use tomet_style::GroupLayout;
use tomet_tree::ValueExt;

/// Per-field metadata schema and constraint rules.
#[derive(Debug, Clone, Default, PartialEq, Config)]
#[config(group = "meta_field")]
pub struct FieldConfig {
    /// Expected semantic data type of the metadata field (e.g. `string`, `list`, `datetime`).
    #[config(key = "meta.<field>.type", type = "string")]
    pub field_type: Option<String>,

    /// Datetime or string format pattern (e.g. `rfc3339`).
    #[config(key = "meta.<field>.format", type = "string")]
    pub format: Option<String>,

    /// Fixed timezone offset string (e.g. `+09:00`).
    #[config(key = "meta.<field>.offset", type = "string")]
    pub offset: Option<String>,

    /// Force trailing newline formatting for this field in `::meta(...)`.
    #[config(key = "meta.<field>.always_newline", default = false)]
    pub always_newline: bool,

    /// Fixed or maximum list length.
    #[config(key = "meta.<field>.length", type = "int")]
    pub length: Option<usize>,

    /// Static string prefix.
    #[config(key = "meta.<field>.prefix", type = "string")]
    pub prefix: Option<String>,
}

fn parse_meta_fields(value: &Value) -> Option<BTreeMap<String, FieldConfig>> {
    let mut fields = BTreeMap::new();
    if let Value::Tuple(tuple) = value {
        for (k, v) in tuple.bindings().named_values() {
            if k != "always_newline"
                && let Value::Tuple(props) = v
            {
                collect_meta_fields(k, props, &mut fields);
            }
        }
    }
    Some(fields)
}

fn is_nested_scope(value: &Value) -> bool {
    matches!(value, Value::Tuple(tuple) if tuple.is_empty() || !tuple.has_no_bindings())
}

fn collect_meta_fields(prefix: &str, props: &Tuple, fields: &mut BTreeMap<String, FieldConfig>) {
    if props.is_empty() {
        fields.entry(prefix.to_string()).or_default();
        return;
    }

    let mut has_leaf_props = false;
    for (pk, pv) in props.bindings().named_values() {
        if let Value::Tuple(sub) = pv
            && is_nested_scope(pv)
        {
            let child_name = format!("{prefix}.{pk}");
            collect_meta_fields(&child_name, sub, fields);
        } else {
            has_leaf_props = true;
        }
    }

    if has_leaf_props {
        parse_meta_field_props(prefix, props, fields);
    }
}

fn parse_field_layout(value: &Value) -> Option<GroupLayout> {
    parse_flag(value).map(|one_per_line| {
        if one_per_line {
            GroupLayout::OnePerLine
        } else {
            GroupLayout::OneLine
        }
    })
}

/// Document metadata formatting and schema rules.
#[derive(Debug, Clone, Default, PartialEq, Config)]
#[config(group = "meta")]
pub struct MetaConfig {
    /// Whether the fields of `::meta(...)` are written one to a line (`true`) or on one line
    /// (`false`). Unset, the formatter leaves each `::meta` as written and the printer writes one
    /// line.
    #[config(
        key = "meta.always_newline",
        type = "bool",
        parse_with = "parse_field_layout"
    )]
    pub field_layout: Option<GroupLayout>,

    /// Per-field schema attributes template for specification generation.
    #[config(flatten)]
    pub field_schema: FieldConfig,

    /// Parsed per-field configuration instances.
    #[config(key = "meta", type = "map", hide, parse_with = "parse_meta_fields")]
    pub fields: BTreeMap<String, FieldConfig>,
}

fn parse_meta_field_props(
    field_name: &str,
    props: &Tuple,
    fields: &mut BTreeMap<String, FieldConfig>,
) {
    let mut field_cfg = fields.get(field_name).cloned().unwrap_or_default();
    for (pk, pv) in props.bindings().named_values() {
        match pk {
            "type" => {
                field_cfg.field_type = match tomet_semantics_core::parse_type_spec(pv) {
                    Ok(ty) => Some(ty.to_string()),
                    Err(_) => pv.as_str().map(String::from),
                };
            }
            "format" => field_cfg.format = pv.as_str().map(String::from),
            "offset" => field_cfg.offset = pv.as_str().map(String::from),
            "always_newline" => {
                if let Some(b) = pv.as_bool() {
                    field_cfg.always_newline = b;
                }
            }
            "length" => {
                if let Some(n) = pv.as_i64() {
                    if n > 0 {
                        field_cfg.length = Some(n as usize);
                    }
                } else if let Some(s) = pv.as_str() {
                    field_cfg.length = s.parse::<usize>().ok();
                }
            }
            "prefix" => field_cfg.prefix = pv.as_str().map(String::from),
            _ => {}
        }
    }
    fields.insert(field_name.to_string(), field_cfg);
}
