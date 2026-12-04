//! =[ tomet-config ]
//!
//! Configuration parsing and styling rule definitions ([`Config`], [`FormatConfig`], [`MetaConfig`], [`WorkspaceConfig`], [`CacheConfig`]).
//!
//! =[ Architecture & Responsibilities ]
//!
//! - (Centralized Configuration Domain)
//!   | `tomet-config` owns configuration data structures and pure parsing
//!   | ([`load_config_from_str`]). Finding and reading a config file off
//!   | disk is `tomet-load-config`'s job, one layer up.
//! - (Root Group Modules)
//!   - (groups) Root configuration groups ([`FormatConfig`], [`MetaConfig`], [`WorkspaceConfig`], [`CacheConfig`], [`RegistryConfig`]).
//!   - (discovery) Configuration parsing and error handling.
//!   - (tree) AST tree normalization and path lookup utilities.

extern crate self as tomet_config;
extern crate self as tomet_spec;

#[doc(hidden)]
pub mod __private {
    pub use crate::tree::{collect_paths, get_path};
    pub use tomet_ast::Value;
    pub use tomet_tree::ValueExt;
}

pub mod discovery;
pub mod groups;
pub mod layer;
pub mod schema;
pub mod tree;

pub use discovery::{ConfigError, load_config_from_str};
pub use groups::{
    CacheConfig, ElementConfig, FieldConfig, FormatConfig, MetaConfig, RegistryConfig,
    WorkspaceConfig, cache, format, meta, registry, workspace,
};
pub use layer::{ConfigLayer, registered_by, registry_entries};
pub use schema::{ConfigEntrySpec, ConfigGroupSpec, ConfigSpecProvider, all_config_specs};
pub use tomet_spec_derive::Config;

use tomet_ast::{Document, Tuple, Value};
use tomet_scalar::Scalar;
use tomet_style::GroupOrder;
use tree::merge_entry;

/// Full Tomet document / vault configuration.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Config {
    pub format: FormatConfig,
    pub meta: MetaConfig,
    pub workspace: WorkspaceConfig,
    pub cache: CacheConfig,
    /// The macros a vault defines with `::macro`: name to template. Not a
    /// setting, so it is not read from the `::settings`/`::config` tree.
    pub macros: std::collections::HashMap<String, tomet_ast::Value>,
    /// The variables a vault declares with `::var`, in the order written.
    pub vars: Vec<(String, tomet_attribute::VarDecl)>,
    pub registry: RegistryConfig,
}

/// Type alias for backward compatibility with earlier code referencing `PrinterConfig`.
pub type PrinterConfig = Config;

impl Config {
    /// The config one file declares, with nothing under or over it.
    pub fn from_doc<B>(doc: &Document<B>) -> Self {
        Self::from_layers([&ConfigLayer::from_doc(doc)])
    }

    /// The config a stack of layers comes to, outermost first: the inner layer
    /// wins, key by key (a tuple with named entries merges; any other tuple or a scalar is replaced), and a
    /// macro, a variable or a registered name is replaced by name. Built once
    /// from the merged value trees, see [`ConfigLayer`].
    pub fn from_layers<'a>(layers: impl IntoIterator<Item = &'a ConfigLayer>) -> Self {
        let mut merged = ConfigLayer::default();
        for layer in layers {
            merged.push_inner(layer);
        }
        Self::from_merged(&merged)
    }

    /// Returns the configured group order for a specific element name (e.g. "link"),
    /// falling back to the global `group_order`.
    pub fn element_group_order(&self, element_name: &str) -> Option<GroupOrder> {
        self.format.element_group_order(element_name)
    }

    /// Configuration for a specific element.
    pub fn element(&self, name: &str) -> Option<&ElementConfig> {
        self.format.element(name)
    }

    /// Reads the typed groups off one value tree assembled from the declarations: `::format` is
    /// the root, the `::field` are its `meta` map (beside the `meta` formatting hints), the
    /// `::workspace` its `workspace` map, the `::cache` its `cache` map, and the registries lists of paths.
    fn from_merged(layer: &ConfigLayer) -> Self {
        let mut root = Tuple::new();
        for (key, value) in layer.format() {
            merge_entry(&mut root, key, value);
        }
        for (name, definition) in layer.fields() {
            let field = Value::Tuple(Tuple::from_named([(name.clone(), definition.clone())]));
            merge_entry(&mut root, "meta", &field);
        }
        for (key, value) in layer.workspace() {
            let entry = Value::Tuple(Tuple::from_named([(key.clone(), value.clone())]));
            merge_entry(&mut root, "workspace", &entry);
        }
        for (key, value) in layer.cache() {
            let entry = Value::Tuple(Tuple::from_named([(key.clone(), value.clone())]));
            merge_entry(&mut root, "cache", &entry);
        }
        let paths = |paths: Vec<String>| {
            Value::Tuple(Tuple::from_unnamed(
                paths.into_iter().map(|p| Value::Scalar(Scalar::Text(p))),
            ))
        };
        root.set("blueprints", paths(layer.blueprint_paths()));
        root.set("vocabularies", paths(layer.vocabulary_paths()));
        root.set("dictionaries", paths(layer.dictionary_paths()));
        let root = Value::Tuple(root);

        Self {
            format: FormatConfig::from_root(&root),
            meta: MetaConfig::from_root(&root),
            workspace: WorkspaceConfig::from_root(&root),
            cache: CacheConfig::from_root(&root),
            macros: layer.macros().clone(),
            vars: layer.vars().to_vec(),
            registry: RegistryConfig::from_root(&root),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tomet_style::{ContentLayout, ParagraphSeparator};

    #[test]
    fn test_fields_declaration_parsing() {
        let src = r#"::field(
  aliases: (
    type: list
    always_newline: true
  )
  created: (
    type: datetime
    format: rfc3339
  )
  modified: (
    type: datetime
    format: rfc3339
  )
)
"#;
        let cfg = load_config_from_str(src).unwrap();
        assert!(cfg.meta.fields.get("aliases").unwrap().always_newline);
        assert_eq!(
            cfg.meta.fields.get("created").unwrap().format.as_deref(),
            Some("rfc3339")
        );
        assert_eq!(
            cfg.meta.fields.get("modified").unwrap().format.as_deref(),
            Some("rfc3339")
        );
    }

    #[test]
    fn callout_style_is_read_from_element_callout() {
        let live = r#"::format(element: (callout: (style: (content: block))))
"#;
        assert_eq!(
            load_config_from_str(live)
                .unwrap()
                .format
                .callout_content_style,
            Some(ContentLayout::Block)
        );

        let retired = r#"::format(callout: (style: (content: block)))
"#;
        assert_eq!(
            load_config_from_str(retired)
                .unwrap()
                .format
                .callout_content_style,
            None
        );
    }

    #[test]
    fn test_workspace_ignore_parsing() {
        let src = r#"::workspace(
  ignore: ("00-09 System/01 Apps/obsidian")
)
"#;
        let cfg = load_config_from_str(src).expect("failed to parse the workspace");
        assert_eq!(
            cfg.workspace.ignore,
            vec!["00-09 System/01 Apps/obsidian".to_string()]
        );
    }

    #[test]
    fn test_code_fence_lines_config() {
        let src = r#"::format(code: (fence: (lines: "marked")))"#;
        let cfg = load_config_from_str(src).expect("parse code.fence.lines");
        assert_eq!(
            cfg.format.code_fence_lines,
            Some(tomet_style::FenceLines::Marked)
        );

        let src_bare = r#"::format(code: (fence: (lines: "bare")))"#;
        let cfg_bare = load_config_from_str(src_bare).expect("parse bare");
        assert_eq!(
            cfg_bare.format.code_fence_lines,
            Some(tomet_style::FenceLines::Bare)
        );
    }

    #[test]
    fn test_section_and_link_spacing_config() {
        let src = r#"::format(
  section: (title: "bare", space_inside_brackets: true, blank_before: true, blank_after: false)
  attribute: (blank_between: false, blank_after: true)
  element: (link: (no_space: true))
)
"#;
        let cfg = load_config_from_str(src).expect("failed to parse format");
        assert_eq!(
            cfg.format.section_title,
            Some(tomet_style::SectionTitleStyle::Bare)
        );
        assert_eq!(
            cfg.format.section_brackets,
            Some(tomet_style::BracketSpacing::Padded)
        );
        assert_eq!(cfg.format.section_blank_before, Some(true));
        assert_eq!(cfg.format.section_blank_after, Some(false));
        assert_eq!(cfg.format.attribute_blank_between, Some(false));
        assert_eq!(cfg.format.attribute_blank_after, Some(true));
        assert_eq!(
            cfg.format.link_target_colon,
            Some(tomet_style::ColonSpacing::Tight)
        );
    }

    #[test]
    fn the_paragraph_separator_is_unset_blank_or_semicolon() {
        let load = |src: &str| {
            load_config_from_str(src)
                .expect("failed to parse format")
                .format
        };
        assert_eq!(load("::format()\n").paragraph_separator, None);
        assert_eq!(
            load("::format(paragraph: (separator: blank))\n").paragraph_separator,
            Some(ParagraphSeparator::Blank)
        );
        assert_eq!(
            load("::format(paragraph: (separator: semicolon))\n").paragraph_separator,
            Some(ParagraphSeparator::Semicolon)
        );
        // A value that is no separator leaves it unset instead of guessing one.
        assert_eq!(
            load("::format(paragraph: (separator: newline))\n").paragraph_separator,
            None
        );
    }

    #[test]
    fn the_widest_key_aligned_is_twenty_columns_unless_set() {
        let load = |src: &str| {
            load_config_from_str(src)
                .expect("failed to parse format")
                .format
        };
        assert_eq!(load("::format()\n").max_key_width(), 20);
        assert_eq!(
            load("::format(tuple: (max_key_width: 8))\n").max_key_width(),
            8
        );
    }

    #[test]
    fn test_group_order_config() {
        let src1 = r#"::format(
  element: (group_order: "content_first")
)
"#;
        let cfg1 = load_config_from_str(src1).expect("failed to parse format");
        assert_eq!(cfg1.format.group_order, Some(GroupOrder::ContentFirst));

        let src2 = r#"::format(
  element: (group_order: "[]()")
)
"#;
        let cfg2 = load_config_from_str(src2).expect("failed to parse format");
        assert_eq!(cfg2.format.group_order, Some(GroupOrder::ContentFirst));

        let src3 = r#"::format(
  element: (group_order: "args_first")
)
"#;
        let cfg3 = load_config_from_str(src3).expect("failed to parse format");
        assert_eq!(cfg3.format.group_order, Some(GroupOrder::ArgsFirst));

        let src4 = r#"::format(
  element: (link: (group_order: "content_first"))
)
"#;
        let cfg4 = load_config_from_str(src4).expect("failed to parse format");
        assert_eq!(cfg4.format.link_group_order, Some(GroupOrder::ContentFirst));
        assert_eq!(cfg4.format.group_order, None);
        assert_eq!(
            cfg4.element_group_order("link"),
            Some(GroupOrder::ContentFirst)
        );
        assert_eq!(cfg4.element_group_order("other"), None);

        let src5 = r#"::format(
  element: (
    group_order: "args_first"
    link: (group_order: "[]()")
  )
)
"#;
        let cfg5 = load_config_from_str(src5).expect("failed to parse format");
        assert_eq!(cfg5.format.group_order, Some(GroupOrder::ArgsFirst));
        assert_eq!(cfg5.format.link_group_order, Some(GroupOrder::ContentFirst));
        assert_eq!(
            cfg5.element_group_order("link"),
            Some(GroupOrder::ContentFirst)
        );
        assert_eq!(
            cfg5.element_group_order("image"),
            Some(GroupOrder::ArgsFirst)
        );
    }

    #[test]
    fn test_dot_notation_variants() {
        let src_deep_dot = r#"::format(
  element.callout.style.content: "expanded"
  list.multiline.style.content: "box"
  element.table.adjust_width: true
  element.table.max_col_width: 80
  element.table.align: "center"
)
"#;
        let cfg = load_config_from_str(src_deep_dot).expect("failed to parse deep dot format");
        assert_eq!(
            cfg.format.callout_content_style,
            Some(ContentLayout::Expanded)
        );
        assert_eq!(
            cfg.format.list_multiline_style_content,
            Some(ContentLayout::Box)
        );
        assert_eq!(cfg.format.table_adjust_width.as_deref(), Some("true"));
        assert_eq!(cfg.format.table_max_col_width, Some(80));
        assert_eq!(cfg.format.table_align.as_deref(), Some("center"));

        let src_mixed = r#"::format(
  element.callout: (
    style.content: "block"
  )
  list.multiline: (
    style.content: "expanded"
  )
)
"#;
        let cfg_mixed = load_config_from_str(src_mixed).expect("failed to parse mixed format");
        assert_eq!(
            cfg_mixed.format.callout_content_style,
            Some(ContentLayout::Block)
        );
        assert_eq!(
            cfg_mixed.format.list_multiline_style_content,
            Some(ContentLayout::Expanded)
        );
    }

    #[test]
    fn a_content_layout_that_is_not_one_is_unset() {
        let src = r#"::format(
  element.callout.style.content: "quote"
  list.multiline.style.content: "bullet"
)
"#;
        let cfg = load_config_from_str(src).expect("parses");
        assert_eq!(cfg.format.callout_content_style, None);
        assert_eq!(cfg.format.list_multiline_style_content, None);
    }

    #[test]
    fn test_dot_notation_meta_and_merge() {
        let src = r#"::format(
  meta.always_newline: true
)
::field(
  url.wiki: (type: list, always_newline: true)
  title: (length: 70)
)
::workspace(
  ignore: ("target", "build")
  unswept: ("tests/fixtures")
)
"#;
        let cfg = load_config_from_str(src).expect("failed to parse meta and workspace");
        assert_eq!(
            cfg.meta.field_layout,
            Some(tomet_style::GroupLayout::OnePerLine)
        );
        assert!(cfg.meta.fields.contains_key("url.wiki"));
        assert!(cfg.meta.fields.get("url.wiki").unwrap().always_newline);
        assert_eq!(cfg.meta.fields.get("title").unwrap().length, Some(70));
        assert_eq!(cfg.workspace.ignore, vec!["target", "build"]);
        assert_eq!(cfg.workspace.unswept, vec!["tests/fixtures"]);
    }

    #[test]
    fn a_dotted_head_is_a_namespaced_attribute_and_sets_nothing() {
        for src in [
            "::macro.copyright(\"(C) 2026\")\n",
            "::format.meta(always_newline: true)\n",
            "::field.author(type: string)\n",
        ] {
            assert_eq!(
                load_config_from_str(src).unwrap(),
                Config::default(),
                "{src}"
            );
        }
        let written_out = load_config_from_str("::std.macro(copyright: \"(C) 2026\")\n").unwrap();
        assert!(written_out.macros.contains_key("copyright"));
    }

    #[test]
    fn grouped_declarations_load() {
        let grouped = load_config_from_str(
            r#"::macro(copyright: "(C) 2026")
::format(meta: (always_newline: true), element: (link: (no_space: true, group_order: "[]()")))
::field(
  aliases: (type: list, always_newline: true)
  url.wiki: (type: list, always_newline: true)
  title: (length: 70)
)
::workspace(ignore: ("target", "build"), unswept: ("tests/fixtures"))
::blueprint(note: @file(note.blueprint.tmt))
::vocabulary(@file(deck.vocabulary.tmt))
::dictionary(tomet: @file(tomet.dict.tmt))
"#,
        )
        .expect("grouped");
        assert_eq!(grouped.macros.len(), 1);
        assert_eq!(
            grouped.meta.field_layout,
            Some(tomet_style::GroupLayout::OnePerLine)
        );
        assert_eq!(grouped.meta.fields.len(), 3);
        assert!(grouped.meta.fields.get("url.wiki").unwrap().always_newline);
        assert_eq!(grouped.meta.fields.get("title").unwrap().length, Some(70));
        assert_eq!(grouped.workspace.ignore, vec!["target", "build"]);
        assert_eq!(grouped.workspace.unswept, vec!["tests/fixtures"]);
    }

    #[test]
    fn test_arbitrary_element_configuration() {
        let src = r#"::format(
  element.note: (
    group_order: "[]()"
    no_space: true
    style.content: "expanded"
    badge: "important"
  )
  element.custom: (
    color: "blue"
    count: 5
  )
)
"#;
        let cfg = load_config_from_str(src).expect("parses custom elements");
        let note = cfg.element("note").expect("note exists");
        assert_eq!(note.group_order, Some(GroupOrder::ContentFirst));
        assert_eq!(note.no_space, Some(tomet_style::ColonSpacing::Tight));
        assert_eq!(note.content_style, Some(ContentLayout::Expanded));
        assert_eq!(
            note.get("badge"),
            Some(&Value::Scalar(Scalar::Text("important".into())))
        );
        assert_eq!(
            note.get("style.content"),
            Some(&Value::Scalar(Scalar::Text("expanded".into())))
        );

        let custom = cfg.element("custom").expect("custom exists");
        assert_eq!(
            custom.get("color"),
            Some(&Value::Scalar(Scalar::Text("blue".into())))
        );
        assert_eq!(custom.get("count"), Some(&Value::Scalar(Scalar::Int(5))));

        assert_eq!(
            cfg.element_group_order("note"),
            Some(GroupOrder::ContentFirst)
        );
        assert_eq!(
            cfg.format.element_target_colon("note"),
            Some(tomet_style::ColonSpacing::Tight)
        );
        assert_eq!(
            cfg.format.element_content_style("note"),
            Some(ContentLayout::Expanded)
        );
    }

    #[test]
    fn workspace_ignore_reads_as_a_list() {
        let cfg = load_config_from_str("::workspace(ignore: (\"target\",))\n").expect("parses");
        assert_eq!(cfg.workspace.ignore, vec!["target"]);
    }

    #[test]
    fn multiline_comma_is_unset_never_between_or_always() {
        let load = |src: &str| {
            load_config_from_str(src)
                .expect("failed to parse format")
                .format
                .tuple_multiline_comma
        };
        assert_eq!(load("::format()\n"), None);
        assert_eq!(
            load("::format(tuple: (multiline_comma: never))\n"),
            Some(tomet_style::MultilineComma::Never)
        );
        assert_eq!(
            load("::format(tuple: (multiline_comma: \"between\"))\n"),
            Some(tomet_style::MultilineComma::Between)
        );
        assert_eq!(
            load("::format(tuple.multiline_comma: always)\n"),
            Some(tomet_style::MultilineComma::Always)
        );
        assert_eq!(load("::format(tuple: (multiline_comma: unknown))\n"), None);
    }

    #[test]
    fn collapse_closing_parens_is_unset_tight_or_aligned() {
        let load = |src: &str| {
            load_config_from_str(src)
                .expect("failed to parse format")
                .format
                .tuple_collapse_closing_parens
        };
        assert_eq!(load("::format()\n"), None);
        assert_eq!(
            load("::format(tuple: (collapse_closing_parens: true))\n"),
            Some(tomet_style::ClosingParens::Tight)
        );
        assert_eq!(
            load("::format(tuple: (collapse_closing_parens: tight))\n"),
            Some(tomet_style::ClosingParens::Tight)
        );
        assert_eq!(
            load("::format(tuple: (collapse_closing_parens: \"aligned\"))\n"),
            Some(tomet_style::ClosingParens::Aligned)
        );
        assert_eq!(
            load("::format(tuple.collapse_closing_parens: spaced)\n"),
            Some(tomet_style::ClosingParens::Aligned)
        );
        assert_eq!(
            load("::format(tuple: (collapse_closing_parens: false))\n"),
            None
        );
        assert_eq!(
            load("::format(tuple: (collapse_closing_parens: off))\n"),
            None
        );
        assert_eq!(
            load("::format(tuple: (collapse_closing_parens: separate))\n"),
            None
        );
        assert_eq!(
            load("::format(tuple: (collapse_closing_parens: unknown))\n"),
            None
        );
    }

    #[test]
    fn dotted_fields_load_consistently_across_scope_and_map_forms() {
        let expected = FieldConfig {
            field_type: Some("list".to_string()),
            always_newline: true,
            ..Default::default()
        };

        for src in [
            "::field(url.wiki { type: list, always_newline: true })\n",
            "::field(url { wiki { type: list, always_newline: true } })\n",
            "::field(url.wiki: (type: list, always_newline: true))\n",
        ] {
            let cfg = load_config_from_str(src).expect("config parses");
            assert_eq!(cfg.meta.fields.get("url.wiki"), Some(&expected), "{src}");
            assert!(!cfg.meta.fields.contains_key("url"), "{src}");
        }

        // Multiple fields under the same prefix and multiple `::field` declarations merge cleanly.
        let multi = load_config_from_str(
            r#"::field(
  url.wiki { type: list, always_newline: true }
  url.source { type: list, always_newline: false }
  empty.leaf {}
)
::field(
  url {
    main { type: string }
    wiki { prefix: "https://" }
  }
)
"#,
        )
        .expect("multi field config parses");
        assert_eq!(
            multi.meta.fields.get("url.wiki"),
            Some(&FieldConfig {
                field_type: Some("list".to_string()),
                always_newline: true,
                prefix: Some("https://".to_string()),
                ..Default::default()
            })
        );
        assert_eq!(
            multi
                .meta
                .fields
                .get("url.source")
                .unwrap()
                .field_type
                .as_deref(),
            Some("list")
        );
        assert_eq!(
            multi
                .meta
                .fields
                .get("url.main")
                .unwrap()
                .field_type
                .as_deref(),
            Some("string")
        );
        assert_eq!(
            multi.meta.fields.get("empty.leaf"),
            Some(&FieldConfig::default())
        );
        assert!(!multi.meta.fields.contains_key("url"));
        assert!(!multi.meta.fields.contains_key("empty"));
    }

    #[test]
    fn dotted_fields_merge_across_layers_regardless_of_form() {
        let doc = |src: &str| {
            ConfigLayer::from_doc(&tomet_ast_parser::parse_document(src).expect("parses"))
        };
        let outer = doc("::field(url.wiki { type: list, always_newline: true })\n");
        let inner_flat = doc("::field(url.wiki: (always_newline: false, prefix: \"wiki:\"))\n");
        let cfg = Config::from_layers([&outer, &inner_flat]);
        assert_eq!(
            cfg.meta.fields.get("url.wiki"),
            Some(&FieldConfig {
                field_type: Some("list".to_string()),
                always_newline: false,
                prefix: Some("wiki:".to_string()),
                ..Default::default()
            })
        );

        let outer_flat = doc("::field(url.wiki: (type: list, always_newline: true))\n");
        let inner_scope = doc("::field(url { wiki { always_newline: false } })\n");
        let cfg2 = Config::from_layers([&outer_flat, &inner_scope]);
        assert_eq!(
            cfg2.meta.fields.get("url.wiki"),
            Some(&FieldConfig {
                field_type: Some("list".to_string()),
                always_newline: false,
                ..Default::default()
            })
        );
    }

    #[test]
    fn quoted_dotted_keys_stay_literal_in_config() {
        for src in [
            "::format(element: (\"a.b\": (color: \"blue\", \"x.y\": 1)))\n",
            "::format(element { \"a.b\" { color: \"blue\", \"x.y\": 1 } })\n",
        ] {
            let cfg = load_config_from_str(src).expect("parses quoted element key");
            assert!(cfg.element("a").is_none(), "{src}");
            let custom = cfg.element("a.b").expect("literal a.b element exists");
            assert_eq!(
                custom.custom.get("color"),
                Some(&Value::Scalar(Scalar::Text("blue".into()))),
                "{src}"
            );
            assert_eq!(
                custom.custom.get("x.y"),
                Some(&Value::Scalar(Scalar::Int(1))),
                "{src}"
            );
            assert!(custom.custom.get("x").is_none(), "{src}");
        }
    }
}
