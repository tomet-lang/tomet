//! Aligning the values of the entries of multi-line `(...)`, `{...}`, `name { ... }` groups,
//! and `.ctmt` root scopes according to `tuple.align_values`.

use std::collections::BTreeMap;

use tomet_ast_parser::{parse_data_document, parse_document};
use tomet_config::PrinterConfig;
use tomet_cst::{SyntaxElement, SyntaxKind as K, SyntaxNode};
use tomet_cst_parser::{parse_cst, parse_cst_data_file};
use tomet_style::ValueAlignment;

use crate::clean::collect_raw_spans;
use crate::edit::{Edit, apply_keeping, is_formattable_tuple_group};

/// Aligns, in a `.tmt` source `src`, the values of consecutive `key: value` lines of each
/// `(...)`, `{...}`, or `name { ... }` group written over several lines, when `tuple.align_values`
/// is on; off, `src` is returned as written.
///
/// ```text
/// ::format(
///   meta:    ( always_newline: true )
///   heading: ( space_inside_brackets: true )
/// )
/// ```
///
/// The colon stays on the key and the padding follows it. A run is the lines that hold one whole
/// `key: value` entry at the group's own depth, with the same indentation, and it ends at a blank
/// line, a comment line, an entry whose value runs over several lines, a nested scope, or any
/// other line. Width is display width, so a wide key counts for two columns a character, and a key
/// wider than `tuple.max_key_width` is left out of the alignment: written `key: value`, it neither
/// widens the others nor ends the run.
///
/// Only spacing changes, and that is checked, not assumed: if the rewritten text does not parse to
/// the `File` it started from, `src` is returned unchanged.
pub fn format_map_alignment(src: &str, config: &PrinterConfig) -> String {
    format_map_alignment_with(
        src,
        config,
        parse_cst,
        parse_document,
        false,
        |doc, spans| collect_raw_spans(doc, spans),
    )
}

/// [`format_map_alignment`] for a standalone cotomet data file (`.ctmt`), aligning top-level
/// root entries as well as entries inside `(...)`, `{...}`, and nested `name { ... }` scopes.
pub fn format_data_map_alignment(src: &str, config: &PrinterConfig) -> String {
    format_map_alignment_with(
        src,
        config,
        parse_cst_data_file,
        parse_data_document,
        true,
        |_, _| {},
    )
}

fn format_map_alignment_with<T, E>(
    src: &str,
    config: &PrinterConfig,
    parse_cst_fn: fn(&str) -> SyntaxNode,
    parse_ast_fn: fn(&str) -> Result<T, E>,
    include_root: bool,
    collect_raw: fn(&T, &mut Vec<(usize, usize)>),
) -> String
where
    T: PartialEq,
{
    if !config.format.tuple_align_values {
        return src.to_string();
    }
    let Ok(doc) = parse_ast_fn(src) else {
        return src.to_string();
    };

    let mut raw_spans = Vec::new();
    collect_raw(&doc, &mut raw_spans);

    let root = parse_cst_fn(src);
    let alignment = ValueAlignment {
        widest_key: config.format.max_key_width(),
    };
    let mut edits = BTreeMap::new();

    for node in root.descendants() {
        let should_align = match node.kind() {
            K::ROOT => include_root,
            K::ARGS | K::META | K::SCOPE => is_formattable_tuple_group(&node),
            _ => false,
        };
        if !should_align {
            continue;
        }
        let start = usize::from(node.text_range().start());
        if raw_spans.iter().any(|&(s, e)| start >= s && start < e) {
            continue;
        }
        align_container(src, &node, alignment, &mut edits);
    }

    if edits.is_empty() {
        return src.to_string();
    }

    let ordered_edits: Vec<Edit> = edits
        .into_iter()
        .map(|(start, (end, text))| (start, end, text))
        .collect();
    apply_keeping(src, ordered_edits, parse_ast_fn).unwrap_or_else(|| src.to_string())
}

/// One line of a run: where its colon-gap sits, its indentation, and its key text.
struct Row<'a> {
    edit_start: usize,
    edit_end: usize,
    current_gap: &'a str,
    indent: &'a str,
    key: &'a str,
}

/// Collects alignment edits for consecutive single-line `NAMED_ENTRY` runs directly inside
/// `container` (`K::ROOT`, `K::ARGS`, `K::META`, or `K::SCOPE`).
fn align_container(
    src: &str,
    container: &SyntaxNode,
    alignment: ValueAlignment,
    edits: &mut BTreeMap<usize, (usize, String)>,
) {
    if container
        .children()
        .any(|c| matches!(c.kind(), K::ERROR | K::TOO_DEEP))
    {
        return;
    }

    let elements: Vec<SyntaxElement> = container.children_with_tokens().collect();
    let slice = match container.kind() {
        K::ROOT => elements.as_slice(),
        K::ARGS => delimited_body(&elements, K::L_PAREN, K::R_PAREN).unwrap_or(&[]),
        K::META | K::SCOPE => delimited_body(&elements, K::L_BRACE, K::R_BRACE).unwrap_or(&[]),
        _ => return,
    };

    if slice.is_empty() {
        return;
    }

    let mut run: Vec<Row<'_>> = Vec::new();
    let mut at_line_start = true;
    let mut line_indent: &str = "";
    let mut current_line_row = false;

    for el in slice {
        match el {
            SyntaxElement::Token(tok) => match tok.kind() {
                K::NEWLINE => {
                    if at_line_start {
                        align_run(&mut run, alignment, edits);
                    }
                    at_line_start = true;
                    line_indent = "";
                    current_line_row = false;
                }
                K::WHITESPACE => {
                    if at_line_start && line_indent.is_empty() {
                        line_indent = &src[usize::from(tok.text_range().start())
                            ..usize::from(tok.text_range().end())];
                    } else if at_line_start {
                        // Multiple consecutive non-indent whitespace tokens (e.g. pipe margins).
                        at_line_start = false;
                        align_run(&mut run, alignment, edits);
                    }
                }
                K::COMMA if current_line_row => {
                    at_line_start = false;
                }
                K::COMMENT if current_line_row && !tok.text().contains('\n') => {
                    at_line_start = false;
                }
                _ => {
                    if current_line_row {
                        run.pop();
                        current_line_row = false;
                    }
                    align_run(&mut run, alignment, edits);
                    at_line_start = false;
                }
            },
            SyntaxElement::Node(node) if node.kind() == K::NAMED_ENTRY => {
                if !at_line_start {
                    if current_line_row {
                        run.pop();
                        current_line_row = false;
                    }
                    align_run(&mut run, alignment, edits);
                    continue;
                }
                at_line_start = false;
                if let Some(row) = extract_row(src, node, line_indent) {
                    if run.last().is_some_and(|last| last.indent != row.indent) {
                        align_run(&mut run, alignment, edits);
                    }
                    run.push(row);
                    current_line_row = true;
                } else {
                    align_run(&mut run, alignment, edits);
                    current_line_row = false;
                }
            }
            SyntaxElement::Node(_) => {
                if current_line_row {
                    run.pop();
                    current_line_row = false;
                }
                align_run(&mut run, alignment, edits);
                at_line_start = false;
            }
        }
    }
    align_run(&mut run, alignment, edits);
}

/// Returns the subslice strictly after the opening line of a multi-line delimited group and
/// before its closing delimiter, or `None` if the group is unclosed or single-line.
fn delimited_body(
    elements: &[SyntaxElement],
    open_kind: K,
    close_kind: K,
) -> Option<&[SyntaxElement]> {
    let open_idx = elements.iter().position(|el| el.kind() == open_kind)?;
    let close_idx = elements
        .iter()
        .rposition(|el| el.kind() == close_kind)
        .filter(|&idx| idx > open_idx)?;
    let inner = &elements[open_idx + 1..close_idx];
    let first_nl = inner.iter().position(|el| el.kind() == K::NEWLINE)?;
    Some(&inner[first_nl + 1..])
}

/// Extracts an alignable single-line `key: value` [`Row`] from `entry`.
fn extract_row<'a>(src: &'a str, entry: &SyntaxNode, indent: &'a str) -> Option<Row<'a>> {
    let range = entry.text_range();
    let slice = &src[usize::from(range.start())..usize::from(range.end())];
    if slice.contains('\n') {
        return None;
    }

    let mut elements = entry.children_with_tokens().peekable();
    let key_el = elements.find(|el| !el.kind().is_trivia())?;
    if key_el.kind() == K::COLON {
        return None;
    }
    let key_start = usize::from(key_el.text_range().start());
    let key_end = usize::from(key_el.text_range().end());
    let key = &src[key_start..key_end];

    let mut saw_colon = false;
    let mut saw_space_after_colon = false;
    let mut val_start = None;

    for el in elements {
        if !saw_colon {
            match el.kind() {
                K::WHITESPACE => {}
                K::COLON => saw_colon = true,
                _ => return None,
            }
        } else {
            match el.kind() {
                K::WHITESPACE => saw_space_after_colon = true,
                K::COMMENT => return None,
                K::NEWLINE => return None,
                _ => {
                    if let Some(node) = el.as_node()
                        && node.kind() == K::CONTENT
                        && node.first_token().is_some_and(|t| t.kind() == K::PIPE)
                    {
                        return None;
                    }
                    val_start = Some(usize::from(el.text_range().start()));
                    break;
                }
            }
        }
    }

    if !saw_colon || !saw_space_after_colon {
        return None;
    }
    let edit_end = val_start?;
    Some(Row {
        edit_start: key_end,
        edit_end,
        current_gap: &src[key_end..edit_end],
        indent,
        key,
    })
}

/// Aligns the rows of a finished run, and empties it.
fn align_run(
    run: &mut Vec<Row<'_>>,
    alignment: ValueAlignment,
    edits: &mut BTreeMap<usize, (usize, String)>,
) {
    let column = alignment.column(run.iter().map(|row| row.key));
    for row in run.drain(..) {
        let pad = alignment.padding(row.key, column);
        let replacement = format!(":{}", " ".repeat(pad));
        if replacement != row.current_gap {
            edits.insert(row.edit_start, (row.edit_end, replacement));
        }
    }
}
