//! CST-based mutation planning and recursive value diffing for [`crate::Document`].

use std::collections::HashSet;

use tomet_ast::cotomet::{Bindings, Member, Scope, Tuple, Value};
use tomet_cst::{SyntaxKind as K, SyntaxNode, TextRange};
use tomet_scalar::Scalar;
use tomet_spelling::{is_bare_scope_head, key_text, scope_head_text};

use crate::EditError;
use crate::cst::{
    ContainerKind, args_parens, collect_matches, common_prefix_len, container_kind,
    detect_child_indent, entry_children, entry_segments, find_deepest_container,
    has_direct_comment, is_at_line_start, line_end_before_eol, line_indent, line_start_of,
    map_entry_value_span, scope_braces, scope_has_comment, scope_head_token_text,
};

#[derive(Debug, Clone)]
struct TextEdit {
    start: usize,
    end: usize,
    replacement: String,
}

fn apply_edits(src: &str, mut edits: Vec<TextEdit>) -> String {
    edits.sort_by(|a, b| b.start.cmp(&a.start).then_with(|| b.end.cmp(&a.end)));
    let mut out = src.to_string();
    let mut last_start = usize::MAX;
    for edit in edits {
        assert!(
            edit.end <= last_start,
            "overlapping text edits: {}..{} vs {}",
            edit.start,
            edit.end,
            last_start
        );
        last_start = edit.start;
        out.replace_range(edit.start..edit.end, &edit.replacement);
    }
    out
}

/// Validates that no key segment is empty and no strict prefix of `path` is bound
/// to a non-map value.
fn check_set_conflicts(body: &Scope, path: &[&str]) -> Result<(), EditError> {
    for (i, &seg) in path.iter().enumerate() {
        if seg.is_empty() {
            return Err(EditError::Conflict {
                path: path[..=i].iter().map(|s| (*s).to_string()).collect(),
                message: "a key must not be empty".to_string(),
            });
        }
    }

    let mut cur: &Bindings = body.bindings();
    for i in 0..path.len() - 1 {
        let seg = path[i];
        let Some(next) = cur.get(seg) else {
            return Ok(());
        };
        match next {
            Member::Scope(s) => cur = s.bindings(),
            Member::Value(Value::Tuple(t)) if t.has_no_items() => cur = t.bindings(),
            Member::Value(other) => {
                let kind = match other {
                    Value::Scalar(_) => "scalar",
                    Value::Constructor(..) => "call",
                    Value::Element(_) => "element",
                    Value::Tuple(_) => "unnamed or mixed tuple",
                };
                return Err(EditError::Conflict {
                    path: path[..=i].iter().map(|s| (*s).to_string()).collect(),
                    message: format!("cannot descend into {kind} value"),
                });
            }
        }
    }

    Ok(())
}

/// Computes the edited source text for `Document::set(path, value)`.
pub(crate) fn set_value(
    src: &str,
    body: &Scope,
    path: &[&str],
    value: &Value,
) -> Result<String, EditError> {
    if path.is_empty() {
        return Err(EditError::EmptyPath);
    }
    check_set_conflicts(body, path)?;

    let root = tomet_cst_parser::parse_cst_data_file(src);
    let matches = collect_matches(&root, path);

    if matches.is_empty() {
        return Ok(insert_new_key(src, &root, path, value));
    }

    let first = &matches[0];
    if matches.len() == 1 && first.is_exact {
        return Ok(update_exact_match(
            src,
            &first.node,
            &first.rel_target_path,
            value,
        ));
    }

    // Multiple matches (reopened scopes or split dotted siblings) or a `TargetIsPrefix`
    // match (e.g. `a.b: 1` when setting `["a"]`): delete extra siblings cleanly and
    // replace the first match in place.
    let surviving = HashSet::from([first.node.text_range()]);
    let extra_nodes: Vec<SyntaxNode> = matches[1..].iter().map(|m| m.node.clone()).collect();
    let mut edits = plan_removals(src, &extra_nodes, &surviving);

    let parent = first
        .node
        .parent()
        .expect("matched node always has a container parent");
    let p_kind = container_kind(&parent).expect("parent of matched entry is a container");
    let (rep_start, rep_end) = replacement_span(&first.node);
    let indent = entry_indent(src, &parent, rep_start);
    let replacement =
        render_replacement_entry(&first.node, p_kind, &first.rel_target_path, value, &indent);
    edits.push(TextEdit {
        start: rep_start,
        end: rep_end,
        replacement,
    });

    Ok(apply_edits(src, edits))
}

fn update_exact_match(
    src: &str,
    node: &SyntaxNode,
    rel_target_path: &[String],
    value: &Value,
) -> String {
    if node.kind() == K::NAMED_ENTRY {
        let (start, end) =
            map_entry_value_span(node).expect("valid cotomet NAMED_ENTRY has a value span");
        let replacement = cotomet_print::print_inline_value(value);
        return apply_edits(
            src,
            vec![TextEdit {
                start,
                end,
                replacement,
            }],
        );
    }

    // Exact SCOPE node.
    let range = node.text_range();
    let start = usize::from(range.start());
    let end = usize::from(range.end());
    let parent = node.parent().expect("SCOPE always has a container parent");
    let indent = entry_indent(src, &parent, start);
    let raw_head = scope_head_token_text(node)
        .unwrap_or_else(|| scope_head_text(rel_target_path.last().unwrap()));

    let replacement = match as_non_empty_map(value) {
        Some(tuple) => render_scope_block_with_head(&raw_head, rel_target_path, tuple, &indent),
        None => format!("{raw_head}: {}", cotomet_print::print_inline_value(value)),
    };

    apply_edits(
        src,
        vec![TextEdit {
            start,
            end,
            replacement,
        }],
    )
}

fn replacement_span(node: &SyntaxNode) -> (usize, usize) {
    let start = usize::from(node.text_range().start());
    if node.kind() == K::NAMED_ENTRY
        && let Some((_, val_end)) = map_entry_value_span(node)
    {
        return (start, val_end);
    }
    (start, usize::from(node.text_range().end()))
}

fn render_replacement_entry(
    node: &SyntaxNode,
    parent_kind: ContainerKind,
    rel_target_path: &[String],
    value: &Value,
    indent: &str,
) -> String {
    if parent_kind == ContainerKind::Args {
        return if rel_target_path.len() == 1 {
            format!(
                "{}: {}",
                key_text(&rel_target_path[0]),
                cotomet_print::print_inline_value(value)
            )
        } else {
            format!(
                "{}: {}",
                rel_target_path.join("."),
                cotomet_print::print_inline_value(value)
            )
        };
    }

    if rel_target_path.len() == 1 {
        let key = &rel_target_path[0];
        if node.kind() == K::SCOPE {
            let raw_head = scope_head_token_text(node).unwrap_or_else(|| scope_head_text(key));
            return match as_non_empty_map(value) {
                Some(tuple) => {
                    render_scope_block_with_head(&raw_head, rel_target_path, tuple, indent)
                }
                None => format!("{raw_head}: {}", cotomet_print::print_inline_value(value)),
            };
        }
        let member = value_to_member(value);
        let unindented = cotomet_print::print_scope_entry(key, &member, 0);
        return indent_continuation_lines(&unindented, indent);
    }

    // `rel_target_path.len() > 1` inside ROOT or SCOPE (only reachable when `node` was a
    // bare dotted entry/scope sharing this prefix).
    let head = rel_target_path.join(".");
    match as_non_empty_map(value) {
        Some(tuple) => render_scope_block_with_head(&head, rel_target_path, tuple, indent),
        None => format!("{head}: {}", cotomet_print::print_inline_value(value)),
    }
}

/// Computes the edited source text for `Document::remove(path)`.
/// Returns `Ok(None)` when `path` does not exist.
pub(crate) fn remove_key(src: &str, path: &[&str]) -> Result<Option<String>, EditError> {
    if path.is_empty() {
        return Err(EditError::EmptyPath);
    }

    let root = tomet_cst_parser::parse_cst_data_file(src);
    let matches = collect_matches(&root, path);
    if matches.is_empty() {
        return Ok(None);
    }

    let target_nodes: Vec<SyntaxNode> = matches.into_iter().map(|m| m.node).collect();
    let edits = plan_removals(src, &target_nodes, &HashSet::new());
    Ok(Some(apply_edits(src, edits)))
}

/// Applies recursive named-map diffing from `target` onto `doc`.
pub(crate) fn apply_target_value(
    src: &mut String,
    body: &mut Scope,
    target: &Value,
) -> Result<(), EditError> {
    let Value::Tuple(target_tuple) = target else {
        return Err(EditError::NonMapRoot);
    };
    if !target_tuple.has_no_items() {
        return Err(EditError::NonMapRoot);
    }

    let mut path = Vec::new();
    diff_maps(src, body, &mut path, target_tuple.bindings())
}

fn diff_maps(
    src: &mut String,
    body: &mut Scope,
    prefix: &mut Vec<String>,
    target: &Bindings,
) -> Result<(), EditError> {
    // 1. Update changed values and insert added keys first so replacing all keys inside a
    //    `SCOPE` does not prematurely prune the `SCOPE` before inserting its new keys.
    for (key, target_member) in target.entries() {
        let Some(target_val) = target_member.as_value() else {
            continue;
        };
        prefix.push(key.to_string());
        let existing = lookup_path(body, prefix).cloned();
        match existing {
            Some(cur_member) => {
                if member_and_value_equivalent(&cur_member, target_val) {
                    prefix.pop();
                    continue;
                }
                if let (Some(_), Some(target_sub)) =
                    (member_bindings(&cur_member), as_non_empty_map(target_val))
                {
                    diff_maps(src, body, prefix, target_sub.bindings())?;
                } else {
                    let path_refs: Vec<&str> = prefix.iter().map(String::as_str).collect();
                    let next_src = set_value(src, body, &path_refs, target_val)?;
                    let parsed = tomet_ast_parser::parse_cotomet_document(&next_src)?;
                    *src = next_src;
                    *body = parsed.body;
                }
            }
            None => {
                let path_refs: Vec<&str> = prefix.iter().map(String::as_str).collect();
                let next_src = set_value(src, body, &path_refs, target_val)?;
                let parsed = tomet_ast_parser::parse_cotomet_document(&next_src)?;
                *src = next_src;
                *body = parsed.body;
            }
        }
        prefix.pop();
    }

    // 2. Remove keys absent from `target`.
    let current_keys: Vec<String> = {
        let cur_bindings = lookup_bindings(body, prefix);
        match cur_bindings {
            Some(b) => b.entries().map(|(k, _)| k.clone()).collect(),
            None => Vec::new(),
        }
    };

    for key in current_keys {
        if !target.contains_key(&key) {
            prefix.push(key);
            let path_refs: Vec<&str> = prefix.iter().map(String::as_str).collect();
            if let Some(next_src) = remove_key(src, &path_refs)? {
                let parsed = tomet_ast_parser::parse_cotomet_document(&next_src)?;
                *src = next_src;
                *body = parsed.body;
            }
            prefix.pop();
        }
    }

    Ok(())
}

fn lookup_bindings<'a>(body: &'a Scope, path: &[String]) -> Option<&'a Bindings> {
    let mut cur = body.bindings();
    for seg in path {
        cur = match cur.get(seg)? {
            Member::Scope(s) => s.bindings(),
            Member::Value(Value::Tuple(t)) if t.has_no_items() => t.bindings(),
            _ => return None,
        };
    }
    Some(cur)
}

fn lookup_path<'a>(body: &'a Scope, path: &[String]) -> Option<&'a Member> {
    let (last, parent) = path.split_last()?;
    lookup_bindings(body, parent)?.get(last)
}

fn member_bindings(member: &Member) -> Option<&Bindings> {
    match member {
        Member::Scope(s) => Some(s.bindings()),
        Member::Value(Value::Tuple(t)) if t.has_no_items() => Some(t.bindings()),
        _ => None,
    }
}

fn member_and_value_equivalent(a: &Member, b: &Value) -> bool {
    match (a, b) {
        (Member::Value(va), vb) => values_equivalent(va, vb),
        (Member::Scope(sa), Value::Tuple(tb)) => {
            tb.has_no_items() && bindings_equivalent(sa.bindings(), tb.bindings())
        }
        _ => false,
    }
}

fn members_equivalent(a: &Member, b: &Member) -> bool {
    match (a, b) {
        (Member::Value(va), Member::Value(vb)) => values_equivalent(va, vb),
        (Member::Scope(sa), Member::Scope(sb)) => bindings_equivalent(sa.bindings(), sb.bindings()),
        (Member::Scope(sa), Member::Value(vb)) => member_and_value_equivalent(&Member::Scope(sa.clone()), vb),
        (Member::Value(va), Member::Scope(sb)) => member_and_value_equivalent(&Member::Scope(sb.clone()), va),
    }
}

fn bindings_equivalent(a: &Bindings, b: &Bindings) -> bool {
    a.len() == b.len()
        && a.entries()
            .zip(b.entries())
            .all(|((ka, ma), (kb, mb))| ka == kb && members_equivalent(ma, mb))
}

fn tuples_equivalent(ta: &Tuple, tb: &Tuple) -> bool {
    ta.items().len() == tb.items().len()
        && ta
            .items()
            .iter()
            .zip(tb.items().iter())
            .all(|(va, vb)| values_equivalent(va, vb))
        && bindings_equivalent(ta.bindings(), tb.bindings())
}

fn values_equivalent(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Scalar(sa), Value::Scalar(sb)) => scalars_equivalent(sa, sb),
        (Value::Tuple(ta), Value::Tuple(tb)) => tuples_equivalent(ta, tb),
        (Value::Constructor(na, aa), Value::Constructor(nb, ab)) => {
            na == nb && tuples_equivalent(aa, ab)
        }
        (Value::Element(ea), Value::Element(eb)) => ea == eb,
        _ => false,
    }
}

fn scalars_equivalent(a: &Scalar, b: &Scalar) -> bool {
    match (a, b) {
        (Scalar::Float(fa), Scalar::Float(fb)) => {
            (fa.is_nan() && fb.is_nan()) || fa.to_bits() == fb.to_bits()
        }
        _ => a == b,
    }
}

// ---------------------------------------------------------------------------
// Insertion
// ---------------------------------------------------------------------------

fn insert_new_key(src: &str, root: &SyntaxNode, path: &[&str], value: &Value) -> String {
    let loc = find_deepest_container(root, path);
    let rem = &path[loc.depth..];

    let edit = match loc.kind {
        ContainerKind::Args => insert_into_args(src, &loc.node, rem, value),
        ContainerKind::Scope | ContainerKind::Root => {
            insert_into_scope_or_root(src, &loc.node, loc.kind, rem, value)
        }
    };

    apply_edits(src, vec![edit])
}

fn best_dotted_sibling(container: &SyntaxNode, rem: &[&str]) -> Option<SyntaxNode> {
    if rem.len() < 2 {
        return None;
    }
    let mut best_shared = 0usize;
    let mut best_node = None;
    for child in entry_children(container) {
        if !matches!(child.kind(), K::NAMED_ENTRY | K::SCOPE) {
            continue;
        }
        let Some(segs) = entry_segments(&child) else {
            continue;
        };
        let shared = common_prefix_len(&segs, rem);
        if shared >= 1 && shared >= best_shared {
            best_shared = shared;
            best_node = Some(child);
        }
    }
    best_node
}

fn insert_into_scope_or_root(
    src: &str,
    container: &SyntaxNode,
    kind: ContainerKind,
    rem: &[&str],
    value: &Value,
) -> TextEdit {
    if let Some(sibling) = best_dotted_sibling(container, rem) {
        let sib_start = usize::from(sibling.text_range().start());
        let sib_indent = entry_indent(src, container, sib_start);
        let entry_inline = if all_bare_identifiers(rem) {
            render_bare_dotted_entry_unindented(rem, value)
        } else {
            render_nested_scope_entry_unindented(rem, value)
        };
        return insert_after_sibling_in_container(
            src,
            container,
            &sibling,
            &sib_indent,
            &entry_inline,
        );
    }

    match kind {
        ContainerKind::Root => {
            let block = render_nested_scope_entry_unindented(rem, value);
            append_at_eof(src, &block)
        }
        ContainerKind::Scope => insert_at_scope_end(src, container, rem, value),
        ContainerKind::Args => unreachable!(),
    }
}

fn insert_at_scope_end(src: &str, scope: &SyntaxNode, rem: &[&str], value: &Value) -> TextEdit {
    let scope_start = usize::from(scope.text_range().start());
    let scope_indent = if is_at_line_start(src, scope_start) {
        line_indent(src, scope_start).to_string()
    } else {
        scope
            .parent()
            .map(|p| entry_indent(src, &p, scope_start))
            .unwrap_or_default()
    };
    let child_indent = detect_child_indent(src, scope, &scope_indent);
    let (open, close) = scope_braces(scope).expect("valid SCOPE has braces");
    let open_end = usize::from(open.text_range().end());
    let close_start = usize::from(close.text_range().start());
    let close_end = usize::from(close.text_range().end());
    let inner_text = &src[open_end..close_start];
    let has_newline = inner_text.contains('\n');
    let children = entry_children(scope);

    // Single-line empty scope without comments: `book {}` or `book { }` -> multiline block.
    if !has_newline && children.is_empty() && !scope_has_comment(scope) {
        let rendered = render_nested_scope_entry_indented(rem, value, &child_indent);
        return TextEdit {
            start: open_end,
            end: close_end,
            replacement: format!("\n{rendered}\n{scope_indent}}}"),
        };
    }

    // Single-line non-empty scope without comments: `book { a: 1 }` -> `book { a: 1, b: 2 }`
    // when the new entry itself is single-line.
    let unindented = render_nested_scope_entry_unindented(rem, value);
    if !has_newline && !children.is_empty() && !unindented.contains('\n') {
        let last = children.last().unwrap();
        let last_end = usize::from(last.text_range().end());
        return insert_inline_after_entry(src, last_end, close_start, &unindented);
    }

    let rendered = indent_all_lines(&unindented, &child_indent);
    if is_at_line_start(src, close_start) {
        let line_start = line_start_of(src, close_start);
        TextEdit {
            start: line_start,
            end: line_start,
            replacement: format!("{rendered}\n"),
        }
    } else {
        TextEdit {
            start: close_start,
            end: close_start,
            replacement: format!("\n{rendered}\n{scope_indent}"),
        }
    }
}

fn insert_into_args(src: &str, args: &SyntaxNode, rem: &[&str], value: &Value) -> TextEdit {
    let sibling = best_dotted_sibling(args, rem);
    let (open, close) = args_parens(args).expect("valid ARGS has parentheses");
    let open_end = usize::from(open.text_range().end());
    let close_start = usize::from(close.text_range().start());
    let inner_text = &src[open_end..close_start];
    let has_newline = inner_text.contains('\n');
    let children = entry_children(args);

    let entry_unindented = if sibling.is_some() {
        if all_bare_identifiers(rem) {
            format!(
                "{}: {}",
                rem.join("."),
                cotomet_print::print_inline_value(value)
            )
        } else {
            // Prefix already opened as a scope in this `ARGS`; must use `SCOPE` syntax to merge.
            render_nested_scope_entry_unindented(rem, value)
        }
    } else {
        render_inline_map_entry(rem, value)
    };

    if let Some(sib) = sibling {
        let sib_start = usize::from(sib.text_range().start());
        let sib_indent = entry_indent(src, args, sib_start);
        return insert_after_sibling_in_container(src, args, &sib, &sib_indent, &entry_unindented);
    }

    if !has_newline {
        if children.is_empty() {
            if !has_direct_comment(args) {
                return TextEdit {
                    start: open_end,
                    end: close_start,
                    replacement: entry_unindented,
                };
            }
            return TextEdit {
                start: close_start,
                end: close_start,
                replacement: if inner_text.ends_with(' ') || inner_text.ends_with('\t') {
                    entry_unindented
                } else {
                    format!(" {entry_unindented}")
                },
            };
        }

        let last = children.last().unwrap();
        let last_end = usize::from(last.text_range().end());
        return insert_inline_after_entry(src, last_end, close_start, &entry_unindented);
    }

    // Multiline `ARGS`.
    let args_line_indent = line_indent(src, usize::from(args.text_range().start())).to_string();
    let child_indent = detect_child_indent(src, args, &args_line_indent);
    let has_trailing_comma = children
        .last()
        .is_some_and(|last| entry_has_trailing_comma_on_line(src, args, last));
    let mut rendered = indent_all_lines(&entry_unindented, &child_indent);
    if has_trailing_comma {
        rendered.push(',');
    }

    if is_at_line_start(src, close_start) {
        let line_start = line_start_of(src, close_start);
        TextEdit {
            start: line_start,
            end: line_start,
            replacement: format!("{rendered}\n"),
        }
    } else {
        TextEdit {
            start: close_start,
            end: close_start,
            replacement: format!("\n{rendered}\n{args_line_indent}"),
        }
    }
}

fn insert_inline_after_entry(
    src: &str,
    entry_end: usize,
    limit_end: usize,
    entry_text: &str,
) -> TextEdit {
    let between = &src[entry_end..limit_end];
    if let Some(comma_rel) = between.find(',') {
        let after_comma = entry_end + comma_rel + 1;
        let ws_len = src[after_comma..limit_end]
            .bytes()
            .take_while(|&b| b == b' ' || b == b'\t')
            .count();
        let insert_at = after_comma + ws_len;
        let prefix = if ws_len == 0 { " " } else { "" };
        TextEdit {
            start: insert_at,
            end: insert_at,
            replacement: format!("{prefix}{entry_text}"),
        }
    } else {
        TextEdit {
            start: entry_end,
            end: entry_end,
            replacement: format!(", {entry_text}"),
        }
    }
}

fn insert_after_sibling_in_container(
    src: &str,
    container: &SyntaxNode,
    sibling: &SyntaxNode,
    sibling_indent: &str,
    entry_unindented: &str,
) -> TextEdit {
    let sib_end = usize::from(sibling.text_range().end());
    let eol = line_end_before_eol(src, sib_end);
    let container_end = usize::from(container.text_range().end());

    // Check if another entry or closing delimiter shares the sibling's closing line.
    let same_line_tail_has_other = container.children_with_tokens().any(|elem| {
        let start = usize::from(elem.text_range().start());
        if start < sib_end || start >= eol {
            return false;
        }
        matches!(
            elem.kind(),
            K::NAMED_ENTRY | K::SCOPE | K::POSITIONAL_ENTRY | K::R_BRACE | K::R_PAREN | K::ERROR
        )
    });

    if same_line_tail_has_other {
        let limit = eol.min(container_end);
        // Check if container is single-line without newlines and entry is single-line.
        let inner_has_newline =
            src[usize::from(container.text_range().start())..container_end].contains('\n');
        if !inner_has_newline && !entry_unindented.contains('\n') {
            return insert_inline_after_entry(src, sib_end, limit, entry_unindented);
        }
        // Multiline entry or multiline container sharing line with `}` / `)` / another entry:
        // insert at `sib_end` (before any `,` that separates `sibling` from what follows).
        let rendered = indent_all_lines(entry_unindented, sibling_indent);
        return TextEdit {
            start: sib_end,
            end: sib_end,
            replacement: format!("\n{rendered}"),
        };
    }

    let had_comma = entry_has_trailing_comma_on_line(src, container, sibling);
    let mut rendered = indent_all_lines(entry_unindented, sibling_indent);
    if had_comma && !rendered.ends_with('}') {
        rendered.push(',');
    }
    TextEdit {
        start: eol,
        end: eol,
        replacement: format!("\n{rendered}"),
    }
}

fn entry_has_trailing_comma_on_line(src: &str, container: &SyntaxNode, entry: &SyntaxNode) -> bool {
    let entry_end = usize::from(entry.text_range().end());
    let eol = line_end_before_eol(src, entry_end);
    container.children_with_tokens().any(|elem| {
        let start = usize::from(elem.text_range().start());
        start >= entry_end && start < eol && elem.kind() == K::COMMA
    })
}

fn append_at_eof(src: &str, block: &str) -> TextEdit {
    let end = src.len();
    let replacement = if src.is_empty() {
        block.to_string()
    } else if src.ends_with('\n') {
        format!("{block}\n")
    } else {
        format!("\n{block}")
    };
    TextEdit {
        start: end,
        end,
        replacement,
    }
}

// ---------------------------------------------------------------------------
// Rendering helpers
// ---------------------------------------------------------------------------

fn all_bare_identifiers(segments: &[&str]) -> bool {
    segments.iter().all(|s| is_bare_scope_head(s))
}

fn as_non_empty_map(value: &Value) -> Option<&Tuple> {
    match value {
        Value::Tuple(t) if !t.is_empty() && t.has_no_items() => Some(t),
        _ => None,
    }
}

fn value_to_member(value: &Value) -> Member {
    match as_non_empty_map(value) {
        Some(tuple) => Member::Scope(tuple_to_scope(tuple)),
        None => Member::Value(value.clone()),
    }
}

fn tuple_to_scope(tuple: &Tuple) -> Scope {
    let entries = tuple.bindings().entries().map(|(k, m)| {
        let member = match m {
            Member::Scope(s) => Member::Scope(s.clone()),
            Member::Value(v) => value_to_member(v),
        };
        (k.clone(), member)
    });
    Scope::from_entries(entries)
}

fn render_inline_map_entry(rem: &[&str], value: &Value) -> String {
    debug_assert!(!rem.is_empty());
    if rem.len() == 1 {
        return format!(
            "{}: {}",
            key_text(rem[0]),
            cotomet_print::print_inline_value(value)
        );
    }
    // If any inner segment is `"0"`, format manually so `Tuple` positional normalization
    // does not collapse `"0"` into an unnamed entry.
    if rem[1..].contains(&"0") {
        let mut inner = cotomet_print::print_inline_value(value);
        for &seg in rem[1..].iter().rev() {
            inner = format!("({}: {inner})", key_text(seg));
        }
        return format!("{}: {inner}", key_text(rem[0]));
    }
    let wrapped = wrap_tail_value(&rem[1..], value);
    format!(
        "{}: {}",
        key_text(rem[0]),
        cotomet_print::print_inline_value(&wrapped)
    )
}

fn render_bare_dotted_entry_unindented(rem: &[&str], value: &Value) -> String {
    let dotted = rem.join(".");
    match as_non_empty_map(value) {
        Some(tuple) => {
            let scope = tuple_to_scope(tuple);
            let dummy = cotomet_print::print_scope_block("_", &scope, 0);
            format!("{dotted}{}", &dummy[1..])
        }
        None => format!("{dotted}: {}", cotomet_print::print_inline_value(value)),
    }
}

fn render_nested_scope_entry_unindented(rem: &[&str], value: &Value) -> String {
    debug_assert!(!rem.is_empty());
    if rem.len() == 1 {
        let member = value_to_member(value);
        return cotomet_print::print_scope_entry(rem[0], &member, 0);
    }
    if rem[1..].contains(&"0") {
        let leaf = render_nested_scope_entry_unindented(&rem[rem.len() - 1..], value);
        let mut block = indent_all_lines(&leaf, "  ");
        for &seg in rem[..rem.len() - 1].iter().rev() {
            let head = scope_head_text(seg);
            block = format!("{head} {{\n{block}\n}}");
            block = indent_all_lines(&block, "  ");
        }
        // Strip the outermost `"  "` added by the final iteration.
        return unindent_two_spaces(&block);
    }
    let wrapped = wrap_tail_value(&rem[1..], value);
    let member = value_to_member(&wrapped);
    cotomet_print::print_scope_entry(rem[0], &member, 0)
}

fn render_nested_scope_entry_indented(rem: &[&str], value: &Value, indent: &str) -> String {
    let unindented = render_nested_scope_entry_unindented(rem, value);
    indent_all_lines(&unindented, indent)
}

fn render_scope_block_with_head(
    raw_head: &str,
    rel_path: &[String],
    tuple: &Tuple,
    indent: &str,
) -> String {
    let scope = tuple_to_scope(tuple);
    let unindented = if rel_path.len() == 1 && raw_head == scope_head_text(&rel_path[0]) {
        cotomet_print::print_scope_block(&rel_path[0], &scope, 0)
    } else {
        let dummy = cotomet_print::print_scope_block("_", &scope, 0);
        format!("{raw_head}{}", &dummy[1..])
    };
    indent_continuation_lines(&unindented, indent)
}

fn wrap_tail_value(tail: &[&str], value: &Value) -> Value {
    let mut acc = value.clone();
    for &seg in tail.iter().rev() {
        acc = Value::Tuple(Tuple::from_named([(seg.to_string(), acc)]));
    }
    acc
}

fn indent_all_lines(text: &str, indent: &str) -> String {
    if indent.is_empty() {
        return text.to_string();
    }
    let mut out = String::with_capacity(text.len() + indent.len() * 4);
    for (i, line) in text.split('\n').enumerate() {
        if i > 0 {
            out.push('\n');
        }
        out.push_str(indent);
        out.push_str(line);
    }
    out
}

fn indent_continuation_lines(text: &str, indent: &str) -> String {
    if indent.is_empty() {
        return text.to_string();
    }
    let mut out = String::with_capacity(text.len() + indent.len() * 4);
    for (i, line) in text.split('\n').enumerate() {
        if i > 0 {
            out.push('\n');
            out.push_str(indent);
        }
        out.push_str(line);
    }
    out
}

fn unindent_two_spaces(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for (i, line) in text.split('\n').enumerate() {
        if i > 0 {
            out.push('\n');
        }
        out.push_str(line.strip_prefix("  ").unwrap_or(line));
    }
    out
}

fn entry_indent(src: &str, container: &SyntaxNode, entry_start: usize) -> String {
    if is_at_line_start(src, entry_start) {
        return line_indent(src, entry_start).to_string();
    }
    let container_indent = match container_kind(container) {
        Some(ContainerKind::Root) => "",
        _ => line_indent(src, usize::from(container.text_range().start())),
    };
    detect_child_indent(src, container, container_indent)
}

// ---------------------------------------------------------------------------
// Deletion & bottom-up empty scope pruning
// ---------------------------------------------------------------------------

fn plan_removals(
    src: &str,
    initial_nodes: &[SyntaxNode],
    surviving_ranges: &HashSet<TextRange>,
) -> Vec<TextEdit> {
    let mut removed_ranges: HashSet<TextRange> =
        initial_nodes.iter().map(|n| n.text_range()).collect();

    // Collect ancestor `SCOPE`s of removed nodes with their nesting depth.
    let mut ancestor_scopes: Vec<(usize, SyntaxNode)> = Vec::new();
    let mut seen_scopes: HashSet<TextRange> = HashSet::new();
    for node in initial_nodes {
        for anc in node.ancestors().skip(1) {
            if anc.kind() == K::SCOPE && seen_scopes.insert(anc.text_range()) {
                let depth = anc.ancestors().count();
                ancestor_scopes.push((depth, anc));
            }
        }
    }

    // Propagate emptiness bottom-up (deepest scope first).
    ancestor_scopes.sort_by_key(|a| std::cmp::Reverse(a.0));
    for (_, scope) in ancestor_scopes {
        let range = scope.text_range();
        if surviving_ranges.contains(&range) {
            continue;
        }
        let all_entries_removed = entry_children(&scope)
            .iter()
            .all(|child| removed_ranges.contains(&child.text_range()));
        if all_entries_removed && !scope_has_comment(&scope) {
            removed_ranges.insert(range);
        }
    }

    // Collect top-level removed nodes (excluding nodes subsumed by a pruned ancestor scope),
    // grouped by parent container.
    let mut top_removed: Vec<SyntaxNode> = Vec::new();
    let mut seen_top: HashSet<TextRange> = HashSet::new();

    for node in initial_nodes {
        let mut highest = node.clone();
        for anc in node.ancestors().skip(1) {
            if removed_ranges.contains(&anc.text_range()) {
                highest = anc;
            }
        }
        if seen_top.insert(highest.text_range()) {
            top_removed.push(highest);
        }
    }

    // Group contiguous runs by immediate parent container.
    let mut parents: Vec<SyntaxNode> = Vec::new();
    let mut seen_parents: HashSet<TextRange> = HashSet::new();
    for node in &top_removed {
        if let Some(parent) = node.parent()
            && seen_parents.insert(parent.text_range())
        {
            parents.push(parent);
        }
    }

    let mut edits = Vec::new();
    for parent in parents {
        plan_container_deletions(src, &parent, &removed_ranges, &mut edits);
    }
    edits
}

fn plan_container_deletions(
    src: &str,
    container: &SyntaxNode,
    removed_ranges: &HashSet<TextRange>,
    edits: &mut Vec<TextEdit>,
) {
    let children = entry_children(container);
    let is_removed = |idx: usize| removed_ranges.contains(&children[idx].text_range());

    let mut i = 0usize;
    while i < children.len() {
        if !is_removed(i) {
            i += 1;
            continue;
        }
        let lo = i;
        while i + 1 < children.len() && is_removed(i + 1) {
            i += 1;
        }
        let hi = i;
        i += 1;

        edits.push(delete_run(src, container, &children, lo, hi));
    }
}

fn delete_run(
    src: &str,
    container: &SyntaxNode,
    children: &[SyntaxNode],
    lo: usize,
    hi: usize,
) -> TextEdit {
    let first_start = usize::from(children[lo].text_range().start());
    let last_end = usize::from(children[hi].text_range().end());

    // 1. Whole-line deletion when the run owns its entire line span.
    if can_delete_whole_lines(src, container, first_start, last_end) {
        let line_start = line_start_of(src, first_start);
        let after_eol = after_line_eol(src, last_end);
        return TextEdit {
            start: line_start,
            end: after_eol,
            replacement: String::new(),
        };
    }

    let c_kind = container_kind(container);

    // 2. All entries in an `ARGS` or `SCOPE` removed on an inline layout without comments inside.
    if lo == 0
        && hi + 1 == children.len()
        && let Some((open_end, close_start)) = inner_delimiter_bounds(container, c_kind)
        && !has_direct_comment(container)
    {
        return TextEdit {
            start: open_end,
            end: close_start,
            replacement: String::new(),
        };
    }

    // 3. Inline removal with a following sibling entry.
    if hi + 1 < children.len() {
        let next_start = usize::from(children[hi + 1].text_range().start());
        let same_line_as_next = line_start_of(src, next_start) == line_start_of(src, last_end);
        let has_comment_between = container.children_with_tokens().any(|elem| {
            let s = usize::from(elem.text_range().start());
            s >= last_end && s < next_start && elem.kind() == K::COMMENT
        });

        if same_line_as_next && !has_comment_between {
            return TextEdit {
                start: first_start,
                end: next_start,
                replacement: String::new(),
            };
        }

        // Next sibling is on a later line (or a comment sits between): delete from
        // `first_start` through the `,` (if any) and spaces before `\n` / comment.
        let end = comma_end_after(src, last_end, next_start);
        return TextEdit {
            start: first_start,
            end,
            replacement: String::new(),
        };
    }

    // 4. Inline removal at the end of `container` with a preceding sibling entry.
    if lo > 0 {
        let prev_end = usize::from(children[lo - 1].text_range().end());
        if line_start_of(src, prev_end) == line_start_of(src, first_start) {
            let has_comment_between = container.children_with_tokens().any(|elem| {
                let s = usize::from(elem.text_range().start());
                s >= prev_end && s < first_start && elem.kind() == K::COMMENT
            });
            if !has_comment_between {
                let limit = inner_delimiter_bounds(container, c_kind)
                    .map(|(_, c)| c)
                    .unwrap_or_else(|| usize::from(container.text_range().end()));
                let end = trailing_comma_end_on_line(src, last_end, limit);
                return TextEdit {
                    start: prev_end,
                    end,
                    replacement: String::new(),
                };
            }
            if let Some(comma_start) = find_comma_between(container, prev_end, first_start) {
                return TextEdit {
                    start: comma_start,
                    end: last_end,
                    replacement: String::new(),
                };
            }
        }
    }

    // 5. Fallback: delete from leading horizontal spaces (or preceding `,` if any) through `last_end`
    //    and any trailing comma on the same line.
    let limit = inner_delimiter_bounds(container, c_kind)
        .map(|(_, c)| c)
        .unwrap_or_else(|| usize::from(container.text_range().end()));
    let del_start = if is_at_line_start(src, first_start) {
        line_start_of(src, first_start)
    } else {
        first_start
    };
    let del_end = trailing_comma_end_on_line(src, last_end, limit);
    TextEdit {
        start: del_start,
        end: del_end,
        replacement: String::new(),
    }
}

fn can_delete_whole_lines(
    src: &str,
    container: &SyntaxNode,
    first_start: usize,
    last_end: usize,
) -> bool {
    if !is_at_line_start(src, first_start) {
        return false;
    }
    let eol = line_end_before_eol(src, last_end);
    for elem in container.children_with_tokens() {
        let s = usize::from(elem.text_range().start());
        if s < last_end || s >= eol {
            continue;
        }
        match elem.kind() {
            K::WHITESPACE | K::COMMA | K::COMMENT | K::NEWLINE => {}
            _ => return false,
        }
    }
    true
}

fn after_line_eol(src: &str, offset: usize) -> usize {
    match src[offset..].find('\n') {
        Some(rel) => offset + rel + 1,
        None => src.len(),
    }
}

fn inner_delimiter_bounds(
    container: &SyntaxNode,
    kind: Option<ContainerKind>,
) -> Option<(usize, usize)> {
    match kind? {
        ContainerKind::Scope => {
            let (open, close) = scope_braces(container)?;
            Some((
                usize::from(open.text_range().end()),
                usize::from(close.text_range().start()),
            ))
        }
        ContainerKind::Args => {
            let (open, close) = args_parens(container)?;
            Some((
                usize::from(open.text_range().end()),
                usize::from(close.text_range().start()),
            ))
        }
        ContainerKind::Root => None,
    }
}

fn comma_end_after(src: &str, start: usize, limit: usize) -> usize {
    let slice = &src[start..limit];
    let mut pos = 0usize;
    let bytes = slice.as_bytes();
    while pos < bytes.len() && (bytes[pos] == b' ' || bytes[pos] == b'\t') {
        pos += 1;
    }
    if bytes.get(pos) == Some(&b',') {
        pos += 1;
        while pos < bytes.len() && (bytes[pos] == b' ' || bytes[pos] == b'\t') {
            pos += 1;
        }
        start + pos
    } else {
        start
    }
}

fn trailing_comma_end_on_line(src: &str, start: usize, limit: usize) -> usize {
    let eol = line_end_before_eol(src, start).min(limit);
    let slice = &src[start..eol];
    let ws = slice
        .bytes()
        .take_while(|&b| b == b' ' || b == b'\t')
        .count();
    if slice.as_bytes().get(ws) == Some(&b',') {
        start + ws + 1
    } else {
        start
    }
}

fn find_comma_between(container: &SyntaxNode, start: usize, end: usize) -> Option<usize> {
    container
        .children_with_tokens()
        .filter_map(|e| e.into_token())
        .find(|t| {
            t.kind() == K::COMMA
                && usize::from(t.text_range().start()) >= start
                && usize::from(t.text_range().end()) <= end
        })
        .map(|t| usize::from(t.text_range().start()))
}
