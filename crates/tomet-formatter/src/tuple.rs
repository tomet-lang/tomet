//! Expanding single-line `(...)` tuples onto multiple lines according to `tuple.layout`.

use tomet_ast_parser::parse_data_document;
use tomet_config::PrinterConfig;
use tomet_cst::{SyntaxElement, SyntaxKind as K, SyntaxNode};
use tomet_cst_parser::parse_cst_data_file;
use tomet_style::{MultilineComma, TupleLayout};

use crate::edit::{
    Edit, apply_keeping, is_element, is_formattable_args_group, leading_indent, line_prefix,
};

/// Expands single-line `(...)` tuple values (and optionally constructor / element call
/// arguments when `tuple.expand_calls` is `true`) in a standalone cotomet file (`.ctmt`)
/// onto multiple lines according to `tuple.layout` (`always` or `auto` with
/// `tuple.max_width` / `tuple.expand_nested`).
///
/// Unset or `inline`, `src` is returned unchanged. Already multi-line tuples, empty `()`,
/// declaration headers (`::kind(...)`), comments, and error recovery nodes are preserved
/// untouched.
///
/// AST equivalence is verified after editing: if re-parsing fails or changes the
/// parsed document, `src` is returned unchanged.
pub fn format_data_tuple_layout(src: &str, config: &PrinterConfig) -> String {
    let Some(layout) = config.format.resolved_tuple_layout() else {
        return src.to_string();
    };
    if matches!(layout, TupleLayout::Inline) {
        return src.to_string();
    }
    let comma = config
        .format
        .tuple_multiline_comma
        .unwrap_or(MultilineComma::Never);
    let expand_calls = config.format.tuple_expand_calls.unwrap_or(false);

    let root = parse_cst_data_file(src);
    let mut edits = Vec::new();
    collect_edits(src, &root, layout, comma, expand_calls, &mut edits);
    if edits.is_empty() {
        return src.to_string();
    }

    edits.sort_by_key(|(start, end, _)| (*start, *end));
    apply_keeping(src, edits, parse_data_document).unwrap_or_else(|| src.to_string())
}

fn collect_edits(
    src: &str,
    node: &SyntaxNode,
    layout: TupleLayout,
    comma: MultilineComma,
    expand_calls: bool,
    edits: &mut Vec<Edit>,
) {
    if is_target_args(node, expand_calls) && !contains_newline_or_comment(node) {
        let range = node.text_range();
        let start = usize::from(range.start());
        let end = usize::from(range.end());
        let indent = leading_indent(src, start);
        let prefix_width = TupleLayout::display_width(line_prefix(src, start));
        if let Some(replacement) =
            render_tuple_args(node, layout, comma, expand_calls, indent, prefix_width)
        {
            if src[start..end] != replacement {
                edits.push((start, end, replacement));
            }
            return;
        }
    }

    for child in node.children() {
        collect_edits(src, &child, layout, comma, expand_calls, edits);
    }
}

/// Whether `node` is a `K::ARGS` eligible for expansion under `expand_calls`.
fn is_target_args(node: &SyntaxNode, expand_calls: bool) -> bool {
    if !is_formattable_args_group(node) {
        return false;
    }
    let Some(parent) = node.parent() else {
        return false;
    };
    if expand_calls {
        match parent.kind() {
            K::NAMED_ENTRY | K::POSITIONAL_ENTRY => true,
            K::INLINE_NEXUS | K::BLOCK_NEXUS => is_element(&parent),
            _ => false,
        }
    } else {
        is_standalone_tuple_args(node)
    }
}

/// Whether `node` is a `K::ARGS` representing a standalone `(...)` tuple value
/// (as opposed to `::decl(...)` or a constructor call `Name(...)`).
fn is_standalone_tuple_args(node: &SyntaxNode) -> bool {
    let Some(parent) = node.parent() else {
        return false;
    };
    if !matches!(parent.kind(), K::NAMED_ENTRY | K::POSITIONAL_ENTRY) {
        return false;
    }
    let args_start = node.text_range().start();
    match parent.kind() {
        K::POSITIONAL_ENTRY => parent
            .children_with_tokens()
            .take_while(|el| el.text_range().start() < args_start)
            .all(|el| matches!(el.kind(), K::WHITESPACE | K::NEWLINE)),
        K::NAMED_ENTRY => {
            let Some(colon) = parent
                .children_with_tokens()
                .find(|el| el.kind() == K::COLON)
            else {
                return false;
            };
            let colon_end = colon.text_range().end();
            parent
                .children_with_tokens()
                .filter(|el| {
                    el.text_range().start() >= colon_end && el.text_range().start() < args_start
                })
                .all(|el| matches!(el.kind(), K::WHITESPACE | K::NEWLINE))
        }
        _ => false,
    }
}

fn contains_newline_or_comment(node: &SyntaxNode) -> bool {
    node.descendants_with_tokens()
        .any(|el| matches!(el.kind(), K::NEWLINE | K::COMMENT | K::ERROR | K::TOO_DEEP))
}

fn direct_entries(args: &SyntaxNode) -> Option<Vec<SyntaxNode>> {
    let mut entries = Vec::new();
    for el in args.children_with_tokens() {
        match el {
            SyntaxElement::Token(tok) => match tok.kind() {
                K::L_PAREN | K::R_PAREN | K::COMMA | K::WHITESPACE => {}
                _ => return None,
            },
            SyntaxElement::Node(child) => match child.kind() {
                K::POSITIONAL_ENTRY | K::NAMED_ENTRY | K::SCOPE => entries.push(child),
                _ => return None,
            },
        }
    }
    Some(entries)
}

fn entry_target_args(entry: &SyntaxNode, expand_calls: bool) -> Option<SyntaxNode> {
    if let Some(args) = entry.children().find(|c| c.kind() == K::ARGS) {
        return is_target_args(&args, expand_calls).then_some(args);
    }
    if expand_calls {
        for child in entry.children() {
            if matches!(child.kind(), K::INLINE_NEXUS | K::BLOCK_NEXUS)
                && is_element(&child)
                && let Some(args) = child.children().find(|c| c.kind() == K::ARGS)
                && is_target_args(&args, expand_calls)
            {
                return Some(args);
            }
        }
    }
    None
}

fn has_nested_container(entries: &[SyntaxNode], expand_calls: bool) -> bool {
    entries.iter().any(|entry| match entry.kind() {
        K::SCOPE => true,
        K::POSITIONAL_ENTRY | K::NAMED_ENTRY => entry_target_args(entry, expand_calls)
            .and_then(|args| direct_entries(&args))
            .is_some_and(|inner| !inner.is_empty()),
        _ => false,
    })
}

fn render_tuple_args(
    args: &SyntaxNode,
    layout: TupleLayout,
    comma: MultilineComma,
    expand_calls: bool,
    indent: &str,
    prefix_width: usize,
) -> Option<String> {
    let entries = direct_entries(args)?;
    if entries.is_empty() {
        return None;
    }

    let inline_text = args.text().to_string();
    let line_width = prefix_width + TupleLayout::display_width(&inline_text);
    let has_nested = has_nested_container(&entries, expand_calls);
    if !layout.should_expand(line_width, has_nested) {
        return None;
    }

    let child_indent = format!("{indent}  ");
    let child_indent_width = TupleLayout::display_width(&child_indent);
    let total = entries.len();

    let mut out = String::from("(\n");
    for (i, entry) in entries.iter().enumerate() {
        out.push_str(&child_indent);
        let rendered = render_entry(
            entry,
            layout,
            comma,
            expand_calls,
            &child_indent,
            child_indent_width,
        );
        out.push_str(&rendered);
        if comma.trailing_for(i, total) {
            out.push(',');
        }
        out.push('\n');
    }
    out.push_str(indent);
    out.push(')');
    Some(out)
}

fn render_entry(
    entry: &SyntaxNode,
    layout: TupleLayout,
    comma: MultilineComma,
    expand_calls: bool,
    indent: &str,
    indent_width: usize,
) -> String {
    match entry.kind() {
        K::POSITIONAL_ENTRY => {
            let text = entry.text().to_string();
            if let Some(child_args) = entry_target_args(entry, expand_calls) {
                let entry_start = usize::from(entry.text_range().start());
                let rel_start = usize::from(child_args.text_range().start()) - entry_start;
                let rel_end = usize::from(child_args.text_range().end()) - entry_start;
                let prefix = text[..rel_start].trim_start();
                let suffix = text[rel_end..].trim_end();
                let prefix_width = indent_width + TupleLayout::display_width(prefix);
                if let Some(expanded) =
                    render_tuple_args(&child_args, layout, comma, expand_calls, indent, prefix_width)
                {
                    return format!("{prefix}{expanded}{suffix}");
                }
            }
            text.trim().to_string()
        }
        K::NAMED_ENTRY => {
            let text = entry.text().to_string();
            let Some(colon) = entry
                .children_with_tokens()
                .find(|el| el.kind() == K::COLON)
            else {
                return text.trim().to_string();
            };
            let entry_start = usize::from(entry.text_range().start());
            let key_end = usize::from(colon.text_range().end()) - entry_start;
            let (key_colon, rest) = text.split_at(key_end);
            let key_prefix = format!("{key_colon} ");
            if let Some(child_args) = entry_target_args(entry, expand_calls) {
                let rel_start = usize::from(child_args.text_range().start()) - entry_start;
                let rel_end = usize::from(child_args.text_range().end()) - entry_start;
                let val_prefix = text[key_end..rel_start].trim_start();
                let suffix = text[rel_end..].trim_end();
                let full_prefix = format!("{key_prefix}{val_prefix}");
                let prefix_width = indent_width + TupleLayout::display_width(&full_prefix);
                if let Some(expanded) =
                    render_tuple_args(&child_args, layout, comma, expand_calls, indent, prefix_width)
                {
                    return format!("{full_prefix}{expanded}{suffix}");
                }
            }
            format!("{key_prefix}{}", rest.trim())
        }
        _ => entry.text().to_string().trim().to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tomet_config::FormatConfig;
    use tomet_style::TupleLayoutMode;

    #[test]
    fn auto_expands_nested_and_wide_tuples_in_ctmt() {
        let src = "\
tags: (a, b)
hero_chips: ((status, label: \"Status\"), (updated, format: \"YYYY-MM-DD\"))
long_list: (alpha, beta, gamma, delta)
empty: ()
icon: Icon(flame, color: \"#f97316\")
";
        let config = PrinterConfig {
            format: FormatConfig {
                tuple_layout: Some(TupleLayoutMode::Auto),
                tuple_max_width: Some(36),
                tuple_expand_nested: Some(true),
                ..Default::default()
            },
            ..Default::default()
        };

        let formatted = format_data_tuple_layout(src, &config);
        assert_eq!(
            formatted,
            "\
tags: (a, b)
hero_chips: (
  (status, label: \"Status\")
  (updated, format: \"YYYY-MM-DD\")
)
long_list: (
  alpha
  beta
  gamma
  delta
)
empty: ()
icon: Icon(flame, color: \"#f97316\")
"
        );
        // Idempotent
        assert_eq!(format_data_tuple_layout(&formatted, &config), formatted);
    }

    #[test]
    fn always_expands_nested_tuples_recursively_with_commas() {
        let src = "m: (a: (1, 2), b: 3)\n";
        let config = PrinterConfig {
            format: FormatConfig {
                tuple_layout: Some(TupleLayoutMode::Always),
                tuple_multiline_comma: Some(MultilineComma::Always),
                ..Default::default()
            },
            ..Default::default()
        };

        let formatted = format_data_tuple_layout(src, &config);
        assert_eq!(
            formatted,
            "\
m: (
  a: (
    1,
    2,
  ),
  b: 3,
)
"
        );
        assert_eq!(format_data_tuple_layout(&formatted, &config), formatted);
    }

    #[test]
    fn expand_calls_expands_constructors_and_elements_but_not_declarations() {
        let src = "\
::kind(shelf, version: \"0.1.0\")
icon: Icon(flame, color: \"#f97316\")
badge: @ui.icon(star, size: 16)
";
        let config = PrinterConfig {
            format: FormatConfig {
                tuple_layout: Some(TupleLayoutMode::Always),
                tuple_expand_calls: Some(true),
                ..Default::default()
            },
            ..Default::default()
        };

        let formatted = format_data_tuple_layout(src, &config);
        assert_eq!(
            formatted,
            "\
::kind(shelf, version: \"0.1.0\")
icon: Icon(
  flame
  color: \"#f97316\"
)
badge: @ui.icon(
  star
  size: 16
)
"
        );
        assert_eq!(format_data_tuple_layout(&formatted, &config), formatted);
    }

    #[test]
    fn unset_or_inline_leaves_source_unchanged() {
        let src = "tags: (a, b)\nmulti: (\n  1\n  2\n)\n";
        assert_eq!(format_data_tuple_layout(src, &PrinterConfig::default()), src);

        let inline_cfg = PrinterConfig {
            format: FormatConfig {
                tuple_layout: Some(TupleLayoutMode::Inline),
                ..Default::default()
            },
            ..Default::default()
        };
        assert_eq!(format_data_tuple_layout(src, &inline_cfg), src);
    }
}
