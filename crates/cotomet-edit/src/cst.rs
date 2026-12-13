//! CST inspection, logical path resolution, and indentation helpers for `.ctmt` files.

use tomet_cst::{SyntaxElement, SyntaxKind as K, SyntaxNode, SyntaxToken};

/// Kind of CST container that holds `NAMED_ENTRY` and `SCOPE` children.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ContainerKind {
    Root,
    Scope,
    Args,
}

/// A CST node matching a logical path (either an exact entry/scope or a deeper
/// dotted entry/scope under the target prefix).
#[derive(Debug, Clone)]
pub(crate) struct MatchedTarget {
    pub node: SyntaxNode,
    /// Path relative to `node`'s immediate CST parent container corresponding to the query path.
    pub rel_target_path: Vec<String>,
    /// True when `entry_segments(&node) == rel_target_path`.
    pub is_exact: bool,
}

/// Deepest existing CST container (`ROOT`, `SCOPE`, or `ARGS`) reachable along a prefix of `path`.
#[derive(Debug, Clone)]
pub(crate) struct ContainerLocation {
    pub node: SyntaxNode,
    pub kind: ContainerKind,
    /// Number of leading segments of `path` consumed to reach `node`.
    pub depth: usize,
}

/// Returns the [`ContainerKind`] of `node` if it can host map entries or scopes.
pub(crate) fn container_kind(node: &SyntaxNode) -> Option<ContainerKind> {
    match node.kind() {
        K::ROOT => Some(ContainerKind::Root),
        K::SCOPE => Some(ContainerKind::Scope),
        K::ARGS => Some(ContainerKind::Args),
        _ => None,
    }
}

/// Returns the direct `NAMED_ENTRY`, `SCOPE`, and `POSITIONAL_ENTRY` children of `container`.
pub(crate) fn entry_children(container: &SyntaxNode) -> Vec<SyntaxNode> {
    container
        .children()
        .filter(|c| matches!(c.kind(), K::NAMED_ENTRY | K::SCOPE | K::POSITIONAL_ENTRY))
        .collect()
}

/// Extracts the logical key path segments of a `NAMED_ENTRY` or `SCOPE` node relative to its
/// immediate parent container.
///
/// Mirrors `tomet_lowering` rules: bare dotted names split on `.`, while quoted keys (`"a.b"`)
/// and numeric/keyword keys (`1.0`, `true`) stay single-segment literal keys.
pub(crate) fn entry_segments(node: &SyntaxNode) -> Option<Vec<String>> {
    match node.kind() {
        K::SCOPE => scope_head_segments(node),
        K::NAMED_ENTRY => map_entry_segments(node),
        _ => None,
    }
}

/// Returns the raw source text of a `SCOPE`'s head (preserving quotes or dotted path spelling).
pub(crate) fn scope_head_token_text(scope: &SyntaxNode) -> Option<String> {
    let mut out = String::new();
    for elem in scope.children_with_tokens() {
        if elem.kind() == K::L_BRACE {
            break;
        }
        if !elem.kind().is_trivia() {
            out.push_str(&elem.to_string());
        }
    }
    (!out.is_empty()).then_some(out)
}

fn scope_head_segments(scope: &SyntaxNode) -> Option<Vec<String>> {
    let head_elems: Vec<SyntaxElement> = scope
        .children_with_tokens()
        .take_while(|e| e.kind() != K::L_BRACE)
        .filter(|e| !e.kind().is_trivia())
        .collect();
    key_path_segments(&head_elems)
}

fn map_entry_segments(entry: &SyntaxNode) -> Option<Vec<String>> {
    let has_colon = entry.children_with_tokens().any(|e| e.kind() == K::COLON);
    if !has_colon {
        return None;
    }

    let key_elems: Vec<SyntaxElement> = entry
        .children_with_tokens()
        .take_while(|e| e.kind() != K::COLON)
        .filter(|e| !e.kind().is_trivia())
        .collect();
    key_path_segments(&key_elems)
}

fn key_path_segments(elems: &[SyntaxElement]) -> Option<Vec<String>> {
    if elems.is_empty() {
        return None;
    }
    if elems.len() == 1 {
        return match &elems[0] {
            SyntaxElement::Token(t) if t.kind() == K::STRING_LITERAL => {
                unescape_quoted_string(t.text()).map(|s| vec![s])
            }
            SyntaxElement::Token(t) if t.kind() == K::IDENT => Some(split_bare_segments(t.text())),
            SyntaxElement::Token(t) => {
                let trimmed = t.text().trim();
                (!trimmed.is_empty()).then(|| vec![trimmed.to_string()])
            }
            SyntaxElement::Node(n) => {
                let text = n.text().to_string();
                let trimmed = text.trim();
                (!trimmed.is_empty()).then(|| vec![trimmed.to_string()])
            }
        };
    }

    let mut segs = Vec::new();
    let mut expect_dot = false;
    for elem in elems {
        if expect_dot {
            if elem.kind() != K::DOT {
                return None;
            }
            expect_dot = false;
            continue;
        }
        match elem {
            SyntaxElement::Token(t) if t.kind() == K::STRING_LITERAL => {
                segs.push(unescape_quoted_string(t.text())?);
                expect_dot = true;
            }
            SyntaxElement::Token(t) if t.kind() == K::IDENT => {
                segs.extend(split_bare_segments(t.text()));
                expect_dot = true;
            }
            SyntaxElement::Token(t)
                if matches!(
                    t.kind(),
                    K::TRUE_KW | K::FALSE_KW | K::NONE_KW | K::AUTO_KW
                ) =>
            {
                segs.push(t.text().to_string());
                expect_dot = true;
            }
            _ => return None,
        }
    }
    (expect_dot && !segs.is_empty()).then_some(segs)
}

fn split_bare_segments(raw: &str) -> Vec<String> {
    if raw.contains('.') {
        raw.split('.').map(str::to_string).collect()
    } else {
        vec![raw.to_string()]
    }
}

/// Unescapes a quoted `"..."` string literal matching `tomet-lowering`.
pub(crate) fn unescape_quoted_string(raw: &str) -> Option<String> {
    let mut chars = raw.chars();
    if chars.next() != Some('"') {
        return None;
    }
    let mut out = String::new();
    while let Some(c) = chars.next() {
        if c == '"' {
            return Some(out);
        }
        if c == '\\' {
            let escaped = chars.next()?;
            out.push(match escaped {
                'n' => '\n',
                'r' => '\r',
                't' => '\t',
                other => other,
            });
        } else {
            out.push(c);
        }
    }
    None
}

/// Returns the byte span `(start, end)` of the value expression inside a `NAMED_ENTRY`,
/// excluding leading trivia after `:`, trailing whitespace, and trailing comments.
pub(crate) fn map_entry_value_span(entry: &SyntaxNode) -> Option<(usize, usize)> {
    let after_colon = entry
        .children_with_tokens()
        .skip_while(|e| e.kind() != K::COLON)
        .skip(1);

    let mut start = None;
    let mut end = None;
    for elem in after_colon {
        if elem.kind() == K::COMMENT {
            if start.is_some() {
                break;
            }
            continue;
        }
        if elem.kind().is_trivia() {
            continue;
        }
        let range = elem.text_range();
        if start.is_none() {
            start = Some(usize::from(range.start()));
        }
        end = Some(usize::from(range.end()));
    }
    Some((start?, end?))
}

/// Returns the `ARGS` node if `entry`'s value is a bare `( ... )` tuple (not a `name(...)` call).
pub(crate) fn map_entry_inline_args(entry: &SyntaxNode) -> Option<SyntaxNode> {
    let after_colon = entry
        .children_with_tokens()
        .skip_while(|e| e.kind() != K::COLON)
        .skip(1);

    let mut value_elems = Vec::new();
    for elem in after_colon {
        if elem.kind() == K::COMMENT {
            if !value_elems.is_empty() {
                break;
            }
            continue;
        }
        if !elem.kind().is_trivia() {
            value_elems.push(elem);
        }
    }

    if value_elems.len() == 1
        && let Some(node) = value_elems[0].as_node()
        && node.kind() == K::ARGS
        && is_named_map_args(node)
    {
        return Some(node.clone());
    }
    None
}

/// Returns `true` if `args` represents an all-named (or empty) map tuple without positional items.
fn is_named_map_args(args: &SyntaxNode) -> bool {
    !args.children().any(|c| match c.kind() {
        K::POSITIONAL_ENTRY => true,
        K::NAMED_ENTRY => entry_segments(&c).is_some_and(|segs| segs.len() == 1 && segs[0] == "0"),
        _ => false,
    })
}

/// Returns `(L_BRACE, R_BRACE)` tokens of a `SCOPE`.
pub(crate) fn scope_braces(scope: &SyntaxNode) -> Option<(SyntaxToken, SyntaxToken)> {
    let open = scope
        .children_with_tokens()
        .filter_map(|e| e.into_token())
        .find(|t| t.kind() == K::L_BRACE)?;
    let close = scope
        .children_with_tokens()
        .filter_map(|e| e.into_token())
        .filter(|t| t.kind() == K::R_BRACE)
        .last()?;
    Some((open, close))
}

/// Returns `(L_PAREN, R_PAREN)` tokens of an `ARGS`.
pub(crate) fn args_parens(args: &SyntaxNode) -> Option<(SyntaxToken, SyntaxToken)> {
    let open = args
        .children_with_tokens()
        .filter_map(|e| e.into_token())
        .find(|t| t.kind() == K::L_PAREN)?;
    let close = args
        .children_with_tokens()
        .filter_map(|e| e.into_token())
        .filter(|t| t.kind() == K::R_PAREN)
        .last()?;
    Some((open, close))
}

/// Returns `true` if `scope` contains any `COMMENT` token directly inside its `{ ... }` body.
pub(crate) fn scope_has_comment(scope: &SyntaxNode) -> bool {
    let Some((open, close)) = scope_braces(scope) else {
        return false;
    };
    let open_end = open.text_range().end();
    let close_start = close.text_range().start();
    scope.children_with_tokens().any(|elem| {
        let range = elem.text_range();
        if range.start() < open_end || range.end() > close_start {
            return false;
        }
        match elem {
            SyntaxElement::Token(t) => t.kind() == K::COMMENT,
            SyntaxElement::Node(n) => {
                n.kind() == K::ERROR
                    && n.descendants_with_tokens()
                        .any(|inner| inner.kind() == K::COMMENT)
            }
        }
    })
}

/// Returns `true` if `node` contains any `COMMENT` token directly inside it (outside child entries).
pub(crate) fn has_direct_comment(node: &SyntaxNode) -> bool {
    node.children_with_tokens().any(|elem| match elem {
        SyntaxElement::Token(t) => t.kind() == K::COMMENT,
        SyntaxElement::Node(n) => {
            n.kind() == K::ERROR
                && n.descendants_with_tokens()
                    .any(|inner| inner.kind() == K::COMMENT)
        }
    })
}

/// Returns all direct header `::name(...)` declarations (`K::BLOCK_NEXUS`) in `root`.
pub(crate) fn header_declarations(root: &SyntaxNode) -> Vec<SyntaxNode> {
    root.children().filter(is_header_declaration).collect()
}

/// Returns `true` if `node` is a `::name(...)` header declaration (`K::BLOCK_NEXUS`).
pub(crate) fn is_header_declaration(node: &SyntaxNode) -> bool {
    node.kind() == K::BLOCK_NEXUS
        && node
            .children()
            .find(|c| c.kind() == K::SIGIL)
            .and_then(|s| s.first_token())
            .is_some_and(|t| t.kind() == K::COLON)
}

/// Returns the written attribute name of a header `::name(...)` declaration (e.g. `"upstream"`
/// or `"ns.attr"`).
pub(crate) fn declaration_name(decl: &SyntaxNode) -> Option<String> {
    if !is_header_declaration(decl) {
        return None;
    }
    decl.children()
        .find(|c| c.kind() == K::SIGIL)?
        .children()
        .find(|c| c.kind() == K::NAME)
        .map(|n| n.text().to_string())
}

/// Finds the first header `::name(...)` declaration in `root` matching written attribute `name`.
pub(crate) fn find_header_declaration(root: &SyntaxNode, name: &str) -> Option<SyntaxNode> {
    header_declarations(root)
        .into_iter()
        .find(|decl| declaration_name(decl).as_deref() == Some(name))
}

/// Returns the `K::ARGS` child of a header `::name(...)` declaration.
pub(crate) fn declaration_args(decl: &SyntaxNode) -> Option<SyntaxNode> {
    decl.children().find(|c| c.kind() == K::ARGS)
}

/// Collects all CST nodes matching `path` (exact nodes or deeper dotted sub-entries)
/// in ascending source order.
pub(crate) fn collect_matches(container: &SyntaxNode, path: &[&str]) -> Vec<MatchedTarget> {
    let mut out = Vec::new();
    collect_matches_in(container, path, &mut out);
    out
}

fn collect_matches_in(container: &SyntaxNode, rem: &[&str], out: &mut Vec<MatchedTarget>) {
    if rem.is_empty() {
        return;
    }
    for child in entry_children(container) {
        let Some(segs) = entry_segments(&child) else {
            continue;
        };
        if segs.len() == rem.len() && segs_match(&segs, rem) {
            out.push(MatchedTarget {
                node: child,
                rel_target_path: rem.iter().map(|s| (*s).to_string()).collect(),
                is_exact: true,
            });
        } else if segs.len() > rem.len() && segs_match(&segs[..rem.len()], rem) {
            out.push(MatchedTarget {
                node: child,
                rel_target_path: rem.iter().map(|s| (*s).to_string()).collect(),
                is_exact: false,
            });
        } else if segs.len() < rem.len() && segs_match(&segs, &rem[..segs.len()]) {
            let next_rem = &rem[segs.len()..];
            match child.kind() {
                K::SCOPE => collect_matches_in(&child, next_rem, out),
                K::NAMED_ENTRY => {
                    if let Some(args) = map_entry_inline_args(&child) {
                        collect_matches_in(&args, next_rem, out);
                    }
                }
                _ => {}
            }
        }
    }
}

/// Finds the deepest existing container (`ROOT`, `SCOPE`, or `ARGS`) along a strict prefix of `path`.
///
/// Ties at equal depth prefer the later container in source order.
pub(crate) fn find_deepest_container(
    container: &SyntaxNode,
    kind: ContainerKind,
    path: &[&str],
) -> ContainerLocation {
    find_deepest_in(container, kind, path, 0)
}

fn find_deepest_in(
    container: &SyntaxNode,
    kind: ContainerKind,
    path: &[&str],
    depth: usize,
) -> ContainerLocation {
    let mut best = ContainerLocation {
        node: container.clone(),
        kind,
        depth,
    };
    let rem = &path[depth..];
    for child in entry_children(container) {
        let Some(segs) = entry_segments(&child) else {
            continue;
        };
        if segs.len() < rem.len() && segs_match(&segs, &rem[..segs.len()]) {
            let next_depth = depth + segs.len();
            let sub = match child.kind() {
                K::SCOPE => Some((child, ContainerKind::Scope)),
                K::NAMED_ENTRY => map_entry_inline_args(&child).map(|a| (a, ContainerKind::Args)),
                _ => None,
            };
            if let Some((sub_node, sub_kind)) = sub {
                let candidate = find_deepest_in(&sub_node, sub_kind, path, next_depth);
                if candidate.depth >= best.depth {
                    best = candidate;
                }
            }
        }
    }
    best
}

pub(crate) fn segs_match(lhs: &[String], rhs: &[&str]) -> bool {
    lhs.len() == rhs.len() && lhs.iter().zip(rhs.iter()).all(|(a, b)| a == b)
}

pub(crate) fn common_prefix_len(segs: &[String], rem: &[&str]) -> usize {
    segs.iter()
        .zip(rem.iter())
        .take_while(|(a, b)| a.as_str() == **b)
        .count()
}

/// Byte offset of the first character on the line containing `offset`.
pub(crate) fn line_start_of(src: &str, offset: usize) -> usize {
    src[..offset].rfind('\n').map_or(0, |i| i + 1)
}

/// Byte offset just before `\n` (or `\r\n`) on the line containing `offset`, or `src.len()`.
pub(crate) fn line_end_before_eol(src: &str, offset: usize) -> usize {
    let end = src[offset..]
        .find('\n')
        .map_or(src.len(), |rel| offset + rel);
    if end > offset && src.as_bytes()[end - 1] == b'\r' {
        end - 1
    } else {
        end
    }
}

/// Leading horizontal whitespace (`' '` or `'\t'`) on the line containing `offset`.
pub(crate) fn line_indent(src: &str, offset: usize) -> &str {
    let start = line_start_of(src, offset);
    let rest = &src[start..];
    let len = rest
        .bytes()
        .take_while(|&b| b == b' ' || b == b'\t')
        .count();
    &rest[..len]
}

/// Returns `true` if only horizontal whitespace (`' '` or `'\t'`) precedes `offset` on its line.
pub(crate) fn is_at_line_start(src: &str, offset: usize) -> bool {
    let start = line_start_of(src, offset);
    src[start..offset].bytes().all(|b| b == b' ' || b == b'\t')
}

/// Detects child indentation inside a multiline `SCOPE` or `ARGS`, falling back to
/// `parent_indent + "  "`.
pub(crate) fn detect_child_indent(
    src: &str,
    container: &SyntaxNode,
    parent_indent: &str,
) -> String {
    let container_line = line_start_of(src, usize::from(container.text_range().start()));
    for elem in container.children_with_tokens() {
        let is_candidate = matches!(
            elem.kind(),
            K::NAMED_ENTRY | K::SCOPE | K::POSITIONAL_ENTRY | K::COMMENT
        );
        if !is_candidate {
            continue;
        }
        let start = usize::from(elem.text_range().start());
        if line_start_of(src, start) > container_line && is_at_line_start(src, start) {
            return line_indent(src, start).to_string();
        }
    }
    format!("{parent_indent}  ")
}
