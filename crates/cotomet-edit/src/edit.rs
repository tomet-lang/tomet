//! CST-based mutation planning and recursive scope diffing for [`crate::Document`].

use std::collections::HashSet;

use tomet_ast::cotomet::{Bindings, Member, Scope, Tuple, Value};
use tomet_cst::{SyntaxKind as K, SyntaxNode, TextRange};
use tomet_scalar::Scalar;
use tomet_spelling::{is_bare_scope_head, key_text, scope_head_text};

use crate::EditError;
use crate::cst::{
    ContainerKind, args_parens, collect_matches, common_prefix_len, container_kind,
    declaration_args, detect_child_indent, entry_children, entry_segments, find_deepest_container,
    find_header_declaration, has_direct_comment, header_declarations, is_at_line_start,
    line_end_before_eol, line_indent, line_start_of, map_entry_value_span, scope_braces,
    scope_has_comment, scope_head_token_text,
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
/// to a non-container value.
fn check_set_conflicts(bindings: &Bindings, path: &[&str]) -> Result<(), EditError> {
    for (i, &seg) in path.iter().enumerate() {
        if seg.is_empty() {
            return Err(EditError::Conflict {
                path: path[..=i].iter().map(|s| (*s).to_string()).collect(),
                message: "a key must not be empty".to_string(),
            });
        }
    }

    let mut cur: &Bindings = bindings;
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
                    Value::Constructor(..) => "constructor",
                    Value::Element(_) => "element",
                    Value::Blocks(_) => "content",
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

/// Computes the edited source text for `Document::set(path, member)`.
pub(crate) fn set_member(
    src: &str,
    body: &Scope,
    path: &[&str],
    member: &Member,
) -> Result<String, EditError> {
    if path.is_empty() {
        return Err(EditError::EmptyPath);
    }
    check_set_conflicts(body.bindings(), path)?;

    let root = tomet_cst_parser::parse_cst_data_file(src);
    Ok(set_in_container(
        src,
        &root,
        ContainerKind::Root,
        path,
        member,
    ))
}

/// Computes the edited source text for `Document::set_attribute_arg(attr, path, member)`.
pub(crate) fn set_attribute_arg(
    src: &str,
    attr: &str,
    existing_args: Option<&Tuple>,
    path: &[&str],
    member: &Member,
) -> Result<String, EditError> {
    if attr.is_empty() {
        return Err(EditError::Conflict {
            path: Vec::new(),
            message: "attribute name must not be empty".to_string(),
        });
    }
    if path.is_empty() {
        return Err(EditError::EmptyPath);
    }

    let empty_bindings = Bindings::new();
    let bindings = existing_args
        .map(Tuple::bindings)
        .unwrap_or(&empty_bindings);
    check_set_conflicts(bindings, path)?;

    let root = tomet_cst_parser::parse_cst_data_file(src);
    if let Some(decl) = find_header_declaration(&root, attr)
        && let Some(args) = declaration_args(&decl)
    {
        return Ok(set_in_container(
            src,
            &args,
            ContainerKind::Args,
            path,
            member,
        ));
    }

    Ok(insert_new_attribute(src, &root, attr, path, member))
}

fn set_in_container(
    src: &str,
    container: &SyntaxNode,
    kind: ContainerKind,
    path: &[&str],
    member: &Member,
) -> String {
    let matches = collect_matches(container, path);

    if matches.is_empty() {
        return insert_new_key(src, container, kind, path, member);
    }

    let first = &matches[0];
    if matches.len() == 1 && first.is_exact {
        return update_exact_match(src, &first.node, &first.rel_target_path, member);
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
    let inline_args = p_kind == ContainerKind::Args && !node_has_newline(src, &parent);
    let replacement = render_replacement_entry(
        src,
        (rep_start, rep_end),
        &first.node,
        &first.rel_target_path,
        member,
        &indent,
        inline_args,
    );
    edits.push(TextEdit {
        start: rep_start,
        end: rep_end,
        replacement,
    });

    apply_edits(src, edits)
}

fn update_exact_match(
    src: &str,
    node: &SyntaxNode,
    rel_target_path: &[String],
    member: &Member,
) -> String {
    let parent = node.parent().expect("matched entry has a container parent");
    let p_kind = container_kind(&parent).expect("parent of matched entry is a container");
    let inline_args = p_kind == ContainerKind::Args && !node_has_newline(src, &parent);

    match (node.kind(), member) {
        (K::NAMED_ENTRY, Member::Value(value)) => {
            let (start, end) =
                map_entry_value_span(node).expect("valid cotomet NAMED_ENTRY has a value span");
            let replacement = value_in_place(src, start, end, "", value);
            apply_edits(
                src,
                vec![TextEdit {
                    start,
                    end,
                    replacement,
                }],
            )
        }
        (K::NAMED_ENTRY, Member::Scope(scope)) => {
            let (start, end) = replacement_span(node);
            let indent = entry_indent(src, &parent, start);
            let head = if rel_target_path.len() == 1 {
                scope_head_text(&rel_target_path[0])
            } else {
                format_dotted_path(rel_target_path)
            };
            let replacement = if inline_args {
                render_inline_scope_with_head(&head, scope)
            } else {
                render_scope_block_with_head(&head, scope, &indent)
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
        (K::SCOPE, Member::Scope(scope)) => {
            let range = node.text_range();
            let start = usize::from(range.start());
            let end = usize::from(range.end());
            let indent = entry_indent(src, &parent, start);
            let raw_head = scope_head_token_text(node)
                .unwrap_or_else(|| scope_head_text(rel_target_path.last().unwrap()));
            let replacement = if inline_args {
                render_inline_scope_with_head(&raw_head, scope)
            } else {
                render_scope_block_with_head(&raw_head, scope, &indent)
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
        (K::SCOPE, Member::Value(value)) => {
            let range = node.text_range();
            let start = usize::from(range.start());
            let end = usize::from(range.end());
            let raw_head = scope_head_token_text(node)
                .unwrap_or_else(|| key_text(rel_target_path.last().unwrap()));
            let replacement = value_in_place(src, start, end, &format!("{raw_head}: "), value);
            apply_edits(
                src,
                vec![TextEdit {
                    start,
                    end,
                    replacement,
                }],
            )
        }
        _ => unreachable!("exact match is always NAMED_ENTRY or SCOPE"),
    }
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

fn format_dotted_path(segs: &[String]) -> String {
    segs.iter()
        .map(|s| scope_head_text(s))
        .collect::<Vec<_>>()
        .join(".")
}

fn render_replacement_entry(
    src: &str,
    (start, end): (usize, usize),
    node: &SyntaxNode,
    rel_target_path: &[String],
    member: &Member,
    indent: &str,
    inline_args: bool,
) -> String {
    match member {
        Member::Value(value) => {
            let key = if rel_target_path.len() == 1 {
                if node.kind() == K::SCOPE {
                    scope_head_token_text(node)
                        .unwrap_or_else(|| key_text(&rel_target_path[0]))
                } else {
                    key_text(&rel_target_path[0])
                }
            } else {
                format_dotted_path(rel_target_path)
            };
            value_in_place(src, start, end, &format!("{key}: "), value)
        }
        Member::Scope(scope) => {
            let head = if rel_target_path.len() == 1 {
                if node.kind() == K::SCOPE {
                    scope_head_token_text(node)
                        .unwrap_or_else(|| scope_head_text(&rel_target_path[0]))
                } else {
                    scope_head_text(&rel_target_path[0])
                }
            } else {
                format_dotted_path(rel_target_path)
            };
            if inline_args {
                render_inline_scope_with_head(&head, scope)
            } else {
                render_scope_block_with_head(&head, scope, indent)
            }
        }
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

/// Computes the edited source text for `Document::remove_attribute_arg(attr, path)`.
/// Returns `Ok(None)` when the attribute or `path` does not exist.
pub(crate) fn remove_attribute_arg(
    src: &str,
    attr: &str,
    path: &[&str],
) -> Result<Option<String>, EditError> {
    if path.is_empty() {
        return Err(EditError::EmptyPath);
    }

    let root = tomet_cst_parser::parse_cst_data_file(src);
    let Some(decl) = find_header_declaration(&root, attr) else {
        return Ok(None);
    };
    let Some(args) = declaration_args(&decl) else {
        return Ok(None);
    };
    let matches = collect_matches(&args, path);
    if matches.is_empty() {
        return Ok(None);
    }

    let target_nodes: Vec<SyntaxNode> = matches.into_iter().map(|m| m.node).collect();
    let removed_ranges = compute_removed_ranges(&target_nodes, &HashSet::new());
    let all_args_removed = entry_children(&args)
        .iter()
        .all(|child| removed_ranges.contains(&child.text_range()));

    if all_args_removed && !has_direct_comment(&args) {
        return Ok(Some(delete_declaration_line(src, &decl)));
    }

    let edits = plan_removals_from_ranges(src, &target_nodes, &removed_ranges);
    Ok(Some(apply_edits(src, edits)))
}

/// Computes the edited source text for `Document::remove_attribute(attr)`.
/// Returns `Ok(None)` when no matching header declaration exists.
pub(crate) fn remove_attribute(src: &str, attr: &str) -> Result<Option<String>, EditError> {
    let root = tomet_cst_parser::parse_cst_data_file(src);
    let Some(decl) = find_header_declaration(&root, attr) else {
        return Ok(None);
    };
    Ok(Some(delete_declaration_line(src, &decl)))
}

fn delete_declaration_line(src: &str, decl: &SyntaxNode) -> String {
    let start = line_start_of(src, usize::from(decl.text_range().start()));
    let end = after_line_eol(src, usize::from(decl.text_range().end()));
    apply_edits(
        src,
        vec![TextEdit {
            start,
            end,
            replacement: String::new(),
        }],
    )
}

fn insert_new_attribute(
    src: &str,
    root: &SyntaxNode,
    attr: &str,
    path: &[&str],
    member: &Member,
) -> String {
    let entry = render_inline_nested_entry(path, member);
    let decl = format!("::{attr}({entry})");

    let decls = header_declarations(root);
    if let Some(last) = decls.last() {
        let last_end = usize::from(last.text_range().end());
        let edit = if src[last_end..].contains('\n') {
            let pos = after_line_eol(src, last_end);
            TextEdit {
                start: pos,
                end: pos,
                replacement: format!("{decl}\n"),
            }
        } else {
            TextEdit {
                start: src.len(),
                end: src.len(),
                replacement: format!("\n{decl}"),
            }
        };
        return apply_edits(src, vec![edit]);
    }

    if src.is_empty() {
        return decl;
    }

    let first_body = entry_children(root).into_iter().next();
    if let Some(body_node) = first_body {
        let body_start = body_node.text_range().start();
        let last_leading_comment_end = root
            .children_with_tokens()
            .take_while(|elem| elem.text_range().start() < body_start)
            .filter(|elem| elem.kind() == K::COMMENT)
            .map(|elem| usize::from(elem.text_range().end()))
            .last();

        let (pos, replacement) = if let Some(comment_end) = last_leading_comment_end {
            let pos = after_line_eol(src, comment_end);
            if starts_with_blank_line(&src[pos..]) {
                (pos, format!("{decl}\n"))
            } else {
                (pos, format!("{decl}\n\n"))
            }
        } else if starts_with_blank_line(src) {
            (0, format!("{decl}\n"))
        } else {
            (0, format!("{decl}\n\n"))
        };
        return apply_edits(
            src,
            vec![TextEdit {
                start: pos,
                end: pos,
                replacement,
            }],
        );
    }

    // No body entries (only comments or whitespace).
    let replacement = if src.ends_with('\n') {
        format!("{decl}\n")
    } else {
        format!("\n{decl}")
    };
    apply_edits(
        src,
        vec![TextEdit {
            start: src.len(),
            end: src.len(),
            replacement,
        }],
    )
}

fn starts_with_blank_line(s: &str) -> bool {
    s.starts_with('\n') || s.starts_with("\r\n")
}

/// Applies recursive scope diffing from `target` onto `doc`.
pub(crate) fn apply_target_scope(
    src: &mut String,
    body: &mut Scope,
    target: &Scope,
) -> Result<(), EditError> {
    let mut path = Vec::new();
    diff_bindings(src, body, &mut path, target.bindings())
}

fn diff_bindings(
    src: &mut String,
    body: &mut Scope,
    prefix: &mut Vec<String>,
    target: &Bindings,
) -> Result<(), EditError> {
    // 1. Update changed members and insert added keys first so replacing all keys inside a
    //    `SCOPE` does not prematurely prune the `SCOPE` before inserting its new keys.
    for (key, target_member) in target.entries() {
        prefix.push(key.to_string());
        let existing = lookup_path(body, prefix).cloned();
        match (existing, target_member) {
            (Some(cur_member), target_member) if members_equal(&cur_member, target_member) => {}
            (Some(Member::Scope(_)), Member::Scope(target_sub)) if !target_sub.is_empty() => {
                diff_bindings(src, body, prefix, target_sub.bindings())?;
            }
            (
                Some(Member::Value(Value::Tuple(cur_t))),
                Member::Value(Value::Tuple(target_t)),
            ) if cur_t.has_no_items() && target_t.has_no_items() && !target_t.is_empty() => {
                diff_bindings(src, body, prefix, target_t.bindings())?;
            }
            (_, target_member) => {
                let path_refs: Vec<&str> = prefix.iter().map(String::as_str).collect();
                let next_src = set_member(src, body, &path_refs, target_member)?;
                let parsed = tomet_ast_parser::parse_cotomet_document(&next_src)?;
                *src = next_src;
                *body = parsed.body;
            }
        }
        prefix.pop();
    }

    // 2. Remove keys absent from `target`.
    let current_keys: Vec<String> = match lookup_bindings(body, prefix) {
        Some(b) => b.entries().map(|(k, _)| k.clone()).collect(),
        None => Vec::new(),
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

fn members_equal(a: &Member, b: &Member) -> bool {
    match (a, b) {
        (Member::Value(va), Member::Value(vb)) => values_equal(va, vb),
        (Member::Scope(sa), Member::Scope(sb)) => bindings_equal(sa.bindings(), sb.bindings()),
        _ => false,
    }
}

fn bindings_equal(a: &Bindings, b: &Bindings) -> bool {
    a.len() == b.len()
        && a.entries()
            .zip(b.entries())
            .all(|((ka, ma), (kb, mb))| ka == kb && members_equal(ma, mb))
}

fn tuples_equal(ta: &Tuple, tb: &Tuple) -> bool {
    ta.items().len() == tb.items().len()
        && ta
            .items()
            .iter()
            .zip(tb.items().iter())
            .all(|(va, vb)| values_equal(va, vb))
        && bindings_equal(ta.bindings(), tb.bindings())
}

fn values_equal(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Scalar(sa), Value::Scalar(sb)) => scalars_equal(sa, sb),
        (Value::Tuple(ta), Value::Tuple(tb)) => tuples_equal(ta, tb),
        (Value::Constructor(na, aa), Value::Constructor(nb, ab)) => {
            na == nb && tuples_equal(aa, ab)
        }
        (Value::Element(ea), Value::Element(eb)) => ea == eb,
        (Value::Blocks(ba), Value::Blocks(bb)) => ba == bb,
        _ => false,
    }
}

fn scalars_equal(a: &Scalar, b: &Scalar) -> bool {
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

fn insert_new_key(
    src: &str,
    container: &SyntaxNode,
    kind: ContainerKind,
    path: &[&str],
    member: &Member,
) -> String {
    let loc = find_deepest_container(container, kind, path);
    let rem = &path[loc.depth..];

    let edit = match loc.kind {
        ContainerKind::Args => insert_into_args(src, &loc.node, rem, member),
        ContainerKind::Scope | ContainerKind::Root => {
            insert_into_scope_or_root(src, &loc.node, loc.kind, rem, member)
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
    member: &Member,
) -> TextEdit {
    if let Some(sibling) = best_dotted_sibling(container, rem) {
        let sib_start = usize::from(sibling.text_range().start());
        let sib_indent = entry_indent(src, container, sib_start);
        let entry_inline = if all_bare_identifiers(rem) {
            render_bare_dotted_entry_unindented(rem, member)
        } else {
            render_nested_scope_entry_unindented(rem, member)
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
            let block = render_nested_scope_entry_unindented(rem, member);
            append_at_eof(src, &block)
        }
        ContainerKind::Scope => insert_at_scope_end(src, container, rem, member),
        ContainerKind::Args => unreachable!(),
    }
}

fn insert_at_scope_end(src: &str, scope: &SyntaxNode, rem: &[&str], member: &Member) -> TextEdit {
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
        let rendered = render_nested_scope_entry_indented(rem, member, &child_indent);
        return TextEdit {
            start: open_end,
            end: close_end,
            replacement: format!("\n{rendered}\n{scope_indent}}}"),
        };
    }

    // Single-line non-empty scope without comments: `book { a: 1 }` -> `book { a: 1, b: 2 }`
    // when the new entry itself is single-line.
    let unindented = render_nested_scope_entry_unindented(rem, member);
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

fn insert_into_args(src: &str, args: &SyntaxNode, rem: &[&str], member: &Member) -> TextEdit {
    let sibling = best_dotted_sibling(args, rem);
    let (open, close) = args_parens(args).expect("valid ARGS has parentheses");
    let open_end = usize::from(open.text_range().end());
    let close_start = usize::from(close.text_range().start());
    let inner_text = &src[open_end..close_start];
    let has_newline = inner_text.contains('\n');
    let children = entry_children(args);

    let entry_unindented = if sibling.is_some() {
        if all_bare_identifiers(rem) {
            if !has_newline {
                render_inline_bare_dotted_entry(rem, member)
            } else {
                render_bare_dotted_entry_unindented(rem, member)
            }
        } else if !has_newline {
            render_inline_nested_entry(rem, member)
        } else {
            render_nested_scope_entry_unindented(rem, member)
        }
    } else if !has_newline {
        render_inline_nested_entry(rem, member)
    } else {
        render_nested_scope_entry_unindented(rem, member)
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
    if has_trailing_comma && !rendered.ends_with('}') {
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
        let inner_has_newline = node_has_newline(src, container);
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

fn node_has_newline(src: &str, node: &SyntaxNode) -> bool {
    let range = node.text_range();
    src[usize::from(range.start())..usize::from(range.end())].contains('\n')
}

// ---------------------------------------------------------------------------
// Rendering helpers
// ---------------------------------------------------------------------------

/// `lead` (what the replacement writes before the value, such as `key: `) and `value`, written
/// in place of `src[start..end]`. Where the line ends after it, the value continues the line it
/// stands on, so a `|` run of content lines up under its first `|` and a tuple measures the
/// line; where more stays on the line (a `,`, a `)`, a trailing comment), it takes the form that
/// leaves the line open.
fn value_in_place(src: &str, start: usize, end: usize, lead: &str, value: &Value) -> String {
    let line_start = src[..start].rfind('\n').map_or(0, |i| i + 1);
    let line_end = src[end..].find('\n').map_or(src.len(), |i| end + i);
    if !src[end..line_end].trim().is_empty() {
        return format!("{lead}{}", cotomet_print::print_inline_value(value));
    }
    let line = format!("{}{lead}", &src[line_start..start]);
    let rest = cotomet_print::print_value_continuing(
        &line,
        value,
        0,
        &cotomet_print::PrintOptions::default(),
    );
    format!("{lead}{rest}")
}

fn all_bare_identifiers(segments: &[&str]) -> bool {
    segments.iter().all(|s| is_bare_scope_head(s))
}

fn render_inline_scope_with_head(raw_head: &str, scope: &Scope) -> String {
    if scope.is_empty() {
        return format!("{raw_head} {{}}");
    }
    let mut out = format!("{raw_head} {{ ");
    for (i, (k, m)) in scope.entries().enumerate() {
        if i > 0 {
            out.push_str(", ");
        }
        write_inline_member(k, m, &mut out);
    }
    out.push_str(" }");
    out
}

fn write_inline_member(key: &str, member: &Member, out: &mut String) {
    match member {
        Member::Value(value) => {
            out.push_str(&key_text(key));
            out.push_str(": ");
            out.push_str(&cotomet_print::print_inline_value(value));
        }
        Member::Scope(scope) => {
            let head = scope_head_text(key);
            out.push_str(&render_inline_scope_with_head(&head, scope));
        }
    }
}

fn render_inline_nested_entry(rem: &[&str], member: &Member) -> String {
    debug_assert!(!rem.is_empty());
    let mut out = String::new();
    if rem.len() == 1 {
        write_inline_member(rem[0], member, &mut out);
        return out;
    }
    let inner = render_inline_nested_entry(&rem[1..], member);
    format!("{} {{ {inner} }}", scope_head_text(rem[0]))
}

fn render_inline_bare_dotted_entry(rem: &[&str], member: &Member) -> String {
    let dotted = rem.join(".");
    match member {
        Member::Scope(scope) => render_inline_scope_with_head(&dotted, scope),
        Member::Value(value) => format!("{dotted}: {}", cotomet_print::print_inline_value(value)),
    }
}

fn render_bare_dotted_entry_unindented(rem: &[&str], member: &Member) -> String {
    let dotted = rem.join(".");
    match member {
        Member::Scope(scope) => render_scope_block_with_head(&dotted, scope, ""),
        Member::Value(value) => {
            let lead = format!("{dotted}: ");
            let rest = cotomet_print::print_value_continuing(
                &lead,
                value,
                0,
                &cotomet_print::PrintOptions::default(),
            );
            format!("{lead}{rest}")
        }
    }
}

fn render_nested_scope_entry_unindented(rem: &[&str], member: &Member) -> String {
    debug_assert!(!rem.is_empty());
    if rem.len() == 1 {
        return cotomet_print::print_scope_entry(rem[0], member, 0);
    }
    let mut acc = member.clone();
    for &seg in rem[1..].iter().rev() {
        acc = Member::Scope(Scope::from_entries([(seg.to_string(), acc)]));
    }
    cotomet_print::print_scope_entry(rem[0], &acc, 0)
}

fn render_nested_scope_entry_indented(rem: &[&str], member: &Member, indent: &str) -> String {
    let unindented = render_nested_scope_entry_unindented(rem, member);
    indent_all_lines(&unindented, indent)
}

fn render_scope_block_with_head(raw_head: &str, scope: &Scope, indent: &str) -> String {
    let dummy = cotomet_print::print_scope_block("_", scope, 0);
    let unindented = format!("{raw_head}{}", &dummy[1..]);
    indent_continuation_lines(&unindented, indent)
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

fn compute_removed_ranges(
    initial_nodes: &[SyntaxNode],
    surviving_ranges: &HashSet<TextRange>,
) -> HashSet<TextRange> {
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

    removed_ranges
}

fn plan_removals(
    src: &str,
    initial_nodes: &[SyntaxNode],
    surviving_ranges: &HashSet<TextRange>,
) -> Vec<TextEdit> {
    let removed_ranges = compute_removed_ranges(initial_nodes, surviving_ranges);
    plan_removals_from_ranges(src, initial_nodes, &removed_ranges)
}

fn plan_removals_from_ranges(
    src: &str,
    initial_nodes: &[SyntaxNode],
    removed_ranges: &HashSet<TextRange>,
) -> Vec<TextEdit> {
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
        plan_container_deletions(src, &parent, removed_ranges, &mut edits);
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
