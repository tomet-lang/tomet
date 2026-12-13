//! Whether a chain of groups read at the end of a line is valid, as the AST would read it.

use std::collections::HashMap;
use tomet_cst::SyntaxKind as K;
use tomet_cst::SyntaxNode;

enum ScopeSlot {
    Leaf,
    Nested(HashMap<String, ScopeSlot>),
}

fn has_entry_separator(prev: &SyntaxNode, next: &SyntaxNode) -> bool {
    let mut cur = prev.last_token().and_then(|t| t.next_token());
    let next_start = next
        .first_token()
        .map(|t| usize::from(t.text_range().start()))
        .unwrap_or(0);
    while let Some(t) = cur {
        if usize::from(t.text_range().start()) >= next_start {
            break;
        }
        if t.kind() == K::COMMA || t.kind() == K::NEWLINE {
            return true;
        }
        cur = t.next_token();
    }
    false
}

fn key_path_segments(elems: &[tomet_cst::SyntaxElement]) -> Option<Vec<String>> {
    if elems.is_empty() {
        return None;
    }
    if elems.len() == 1 {
        match &elems[0] {
            tomet_cst::SyntaxElement::Token(t) => match t.kind() {
                K::STRING_LITERAL => return unquote_key(t.text()).map(|s| vec![s]),
                K::IDENT => {
                    let segs: Vec<String> = t.text().split('.').map(str::to_string).collect();
                    return (!segs.iter().any(|s| s.is_empty())).then_some(segs);
                }
                K::FLOAT_NUMBER
                | K::INT_NUMBER
                | K::TRUE_KW
                | K::FALSE_KW
                | K::NONE_KW
                | K::AUTO_KW => return Some(vec![t.text().to_string()]),
                _ => {}
            },
            tomet_cst::SyntaxElement::Node(n) if n.kind() == K::SLOT => {
                let text = n.text().to_string();
                return (!text.is_empty()).then(|| vec![text]);
            }
            _ => {}
        }
    }
    if elems
        .iter()
        .any(|e| matches!(e.kind(), K::SLOT | K::DOT | K::STRING_LITERAL))
    {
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
                tomet_cst::SyntaxElement::Node(n) if n.kind() == K::SLOT => {
                    let text = n.text().to_string();
                    if text.is_empty() {
                        return None;
                    }
                    segs.push(text);
                    expect_dot = true;
                }
                tomet_cst::SyntaxElement::Token(t) if t.kind() == K::STRING_LITERAL => {
                    segs.push(unquote_key(t.text())?);
                    expect_dot = true;
                }
                tomet_cst::SyntaxElement::Token(t) if t.kind() == K::IDENT => {
                    for part in t.text().split('.') {
                        if part.is_empty() {
                            return None;
                        }
                        segs.push(part.to_string());
                    }
                    expect_dot = true;
                }
                tomet_cst::SyntaxElement::Token(t)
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
        return (expect_dot && !segs.is_empty()).then_some(segs);
    }
    let raw: String = elems.iter().map(|e| e.to_string()).collect();
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    unquote_key(trimmed)
        .or_else(|| Some(trimmed.to_string()))
        .map(|s| vec![s])
}

fn map_entry_segments(node: &SyntaxNode) -> Option<Vec<String>> {
    let has_colon = node.children_with_tokens().any(|e| e.kind() == K::COLON);
    if !has_colon {
        return None;
    }
    let key_elems: Vec<tomet_cst::SyntaxElement> = node
        .children_with_tokens()
        .take_while(|e| e.kind() != K::COLON)
        .filter(|e| !e.kind().is_trivia())
        .collect();
    key_path_segments(&key_elems)
}

fn unquote_key(raw: &str) -> Option<String> {
    if raw.len() >= 2 && raw.starts_with('"') && raw.ends_with('"') {
        let inner = &raw[1..raw.len() - 1];
        (!inner.is_empty()).then(|| inner.to_string())
    } else {
        None
    }
}

fn scope_head_segments(node: &SyntaxNode) -> Option<Vec<String>> {
    let head_elems: Vec<tomet_cst::SyntaxElement> = node
        .children_with_tokens()
        .take_while(|e| e.kind() != K::L_BRACE)
        .filter(|e| !e.kind().is_trivia())
        .collect();
    key_path_segments(&head_elems)
}

fn record_leaf(scope: &mut HashMap<String, ScopeSlot>, key: String) -> bool {
    if scope.contains_key(&key) {
        return false;
    }
    scope.insert(key, ScopeSlot::Leaf);
    true
}

fn open_scope_path<'a>(
    mut scope: &'a mut HashMap<String, ScopeSlot>,
    segments: &[String],
) -> Option<&'a mut HashMap<String, ScopeSlot>> {
    for seg in segments {
        let entry = scope
            .entry(seg.clone())
            .or_insert_with(|| ScopeSlot::Nested(HashMap::new()));
        match entry {
            ScopeSlot::Nested(inner) => scope = inner,
            ScopeSlot::Leaf => return None,
        }
    }
    Some(scope)
}

fn record_path(scope: &mut HashMap<String, ScopeSlot>, segments: &[String]) -> bool {
    let Some((leaf, prefix)) = segments.split_last() else {
        return false;
    };
    let Some(target) = open_scope_path(scope, prefix) else {
        return false;
    };
    record_leaf(target, leaf.clone())
}

fn validate_scope(node: &SyntaxNode, parent_scope: &mut HashMap<String, ScopeSlot>) -> bool {
    if !node.children_with_tokens().any(|e| e.kind() == K::R_BRACE) {
        return false;
    }
    let Some(segments) = scope_head_segments(node) else {
        return false;
    };
    let Some(target) = open_scope_path(parent_scope, &segments) else {
        return false;
    };

    let entry_children: Vec<SyntaxNode> = node
        .children()
        .filter(|c| {
            matches!(
                c.kind(),
                K::NAMED_ENTRY | K::POSITIONAL_ENTRY | K::SCOPE | K::ERROR | K::TOO_DEEP
            )
        })
        .collect();

    for (i, child) in entry_children.iter().enumerate() {
        match child.kind() {
            K::NAMED_ENTRY => {
                let Some(segs) = map_entry_segments(child) else {
                    return false;
                };
                if !record_path(target, &segs) {
                    return false;
                }
            }
            K::SCOPE => {
                if !validate_scope(child, target) {
                    return false;
                }
            }
            _ => return false,
        }
        if i + 1 < entry_children.len() && !has_entry_separator(child, &entry_children[i + 1]) {
            return false;
        }
    }
    true
}

fn validate_args_group(node: &SyntaxNode) -> bool {
    let closed = node.children_with_tokens().any(|e| e.kind() == K::R_PAREN)
        || node.text().to_string().trim_end().ends_with(')');
    let entry_children: Vec<SyntaxNode> = node
        .children()
        .filter(|c| {
            matches!(
                c.kind(),
                K::NAMED_ENTRY | K::POSITIONAL_ENTRY | K::SCOPE | K::ERROR | K::TOO_DEEP
            )
        })
        .collect();

    if entry_children.is_empty() {
        return closed;
    }
    if !closed {
        return false;
    }

    let mut scope = HashMap::new();
    for (i, child) in entry_children.iter().enumerate() {
        match child.kind() {
            K::ERROR => return false,
            K::NAMED_ENTRY => {
                let Some(segs) = map_entry_segments(child) else {
                    return false;
                };
                if !record_path(&mut scope, &segs) {
                    return false;
                }
            }
            K::SCOPE => {
                if !validate_scope(child, &mut scope) {
                    return false;
                }
            }
            K::POSITIONAL_ENTRY => {}
            _ => return false,
        }
        if i + 1 < entry_children.len() && !has_entry_separator(child, &entry_children[i + 1]) {
            return false;
        }
    }
    true
}

fn validate_meta_group(node: &SyntaxNode) -> bool {
    let closed = node.children_with_tokens().any(|e| e.kind() == K::R_BRACE);
    if !closed {
        return false;
    }
    let mut scope = HashMap::new();
    let entry_children: Vec<SyntaxNode> = node
        .children()
        .filter(|c| {
            matches!(
                c.kind(),
                K::NAMED_ENTRY | K::POSITIONAL_ENTRY | K::SCOPE | K::ERROR | K::TOO_DEEP
            )
        })
        .collect();

    for (i, child) in entry_children.iter().enumerate() {
        match child.kind() {
            K::ERROR => return false,
            K::NAMED_ENTRY => {
                let Some(segs) = map_entry_segments(child) else {
                    return false;
                };
                if !record_path(&mut scope, &segs) {
                    return false;
                }
            }
            K::SCOPE => {
                if !validate_scope(child, &mut scope) {
                    return false;
                }
            }
            K::POSITIONAL_ENTRY => {
                let first_non_trivia = child.children_with_tokens().find(|e| !e.kind().is_trivia());
                match first_non_trivia {
                    Some(tomet_cst::SyntaxElement::Node(n))
                        if matches!(
                            n.kind(),
                            K::ARGS | K::INLINE_NEXUS | K::BLOCK_NEXUS | K::EXPR
                        ) => {}
                    _ => return false,
                }
            }
            _ => return false,
        }
        if i + 1 < entry_children.len() && !has_entry_separator(child, &entry_children[i + 1]) {
            return false;
        }
    }
    true
}

fn validate_id_group(node: &SyntaxNode) -> bool {
    let closed = node.children_with_tokens().any(|e| e.kind() == K::R_PAREN);
    if !closed {
        return false;
    }
    let mut tokens_inside = Vec::new();
    let mut seen_lparen = false;
    for elem in node.children_with_tokens() {
        if elem.kind() == K::L_PAREN {
            seen_lparen = true;
            continue;
        }
        if elem.kind() == K::R_PAREN {
            break;
        }
        if seen_lparen {
            match elem {
                tomet_cst::SyntaxElement::Token(t) => {
                    if !t.kind().is_trivia() && t.kind() != K::COMMENT {
                        tokens_inside.push(t);
                    }
                }
                tomet_cst::SyntaxElement::Node(n) => {
                    if n.kind() == K::CONTENT {
                        return false;
                    }
                    for t in n.descendants_with_tokens().filter_map(|e| e.into_token()) {
                        if !t.kind().is_trivia() && t.kind() != K::COMMENT {
                            tokens_inside.push(t);
                        }
                    }
                }
            }
        }
    }
    if tokens_inside.len() != 1 {
        return false;
    }
    let tok = &tokens_inside[0];
    tok.kind() == K::NAME
        || tok.kind() == K::IDENT
        || tok
            .text()
            .chars()
            .all(|c| c.is_alphanumeric() || c == '_' || c == '-')
}

fn validate_connect(node: &SyntaxNode) -> bool {
    if node
        .children()
        .any(|n| n.kind() == K::ID_GROUP || n.kind() == K::ERROR)
    {
        return false;
    }
    let has_name = node.children().any(|n| n.kind() == K::NAME)
        || node.children().any(|n| n.kind() == K::SIGIL);
    if !has_name {
        let mut group_count = 0;
        for child in node.children() {
            match child.kind() {
                K::ARGS => {
                    if !validate_args_group(&child) {
                        return false;
                    }
                    group_count += 1;
                }
                K::META => {
                    if !validate_meta_group(&child) {
                        return false;
                    }
                    group_count += 1;
                }
                _ => return false,
            }
        }
        group_count > 0
    } else {
        // Only what is structurally a connect: whether it stands on a primary group is
        // lowering's to refuse, so that a bracket-less body and a full-form head agree.
        for child in node.children() {
            match child.kind() {
                K::NAME | K::SIGIL => {}
                K::ARGS => {
                    if !validate_args_group(&child) {
                        return false;
                    }
                }
                K::META => {
                    if !validate_meta_group(&child) {
                        return false;
                    }
                }
                K::CONTENT => {}
                K::CONNECT => {
                    if !validate_connect(&child) {
                        return false;
                    }
                }
                _ => return false,
            }
        }
        true
    }
}

pub(super) fn is_valid_tail_group_list(groups: &[SyntaxNode]) -> bool {
    if groups.is_empty() {
        return false;
    }
    let mut seen_args = false;
    let mut seen_meta = false;
    let mut seen_id = false;

    for child in groups {
        match child.kind() {
            K::SIGIL | K::SECTION_HEADING | K::NAME | K::BODY => {}
            K::LIST
            | K::INLINE_NEXUS
            | K::EXPR
            | K::SLOT
            | K::ESCAPE
            | K::EMPHASIS
            | K::STRONG
            | K::STRIKEOUT
            | K::CODE_SPAN
            | K::AUTOLINK => {}
            K::CONTENT => return false,
            K::ERROR => return false,
            K::ARGS => {
                if seen_args || !validate_args_group(child) {
                    return false;
                }
                seen_args = true;
            }
            K::META => {
                if seen_meta || !validate_meta_group(child) {
                    return false;
                }
                seen_meta = true;
            }
            K::ID_GROUP => {
                if seen_id || !validate_id_group(child) {
                    return false;
                }
                seen_id = true;
            }
            K::CONNECT => {
                if !validate_connect(child) {
                    return false;
                }
            }
            _ => return false,
        }
    }
    true
}

pub(super) fn tail_claims_something(groups: &[SyntaxNode]) -> bool {
    groups
        .iter()
        .any(|g| matches!(g.kind(), K::ARGS | K::META | K::ID_GROUP | K::CONNECT))
}

#[cfg(test)]
mod tests {
    use super::is_valid_tail_group_list;
    use tomet_cst::{SyntaxKind as K, SyntaxNode};

    fn parse_heading_groups(src: &str) -> Vec<SyntaxNode> {
        let root = crate::parse_cst(src);
        let heading = root
            .descendants()
            .find(|n| n.kind() == K::SECTION_HEADING)
            .expect("section heading");
        heading
            .children()
            .filter(|c| matches!(c.kind(), K::ARGS | K::META | K::ID_GROUP | K::CONNECT))
            .collect()
    }

    #[test]
    fn dotted_map_entries_reject_parent_child_collisions_in_tail_validity() {
        for rejected in [
            "= H { a.b: 1, a: 2 }\n",
            "= H { a: 1, a.b: 2 }\n",
            "= H { a.b: 1, a.b: 2 }\n",
            "= H { a.b: 1, a { b: 2 } }\n",
            "= H { a { b: 1 }, a.b: 2 }\n",
            "= H { s { a.b: 1, a: 2 } }\n",
            "= H { true.a: 1, true: 2 }\n",
            "= H ::meta(a.b: 1, a: 2)\n",
            "= H ::meta(a: 1, a.b: 2)\n",
            "= H { \"a\".\"b\": 1, \"a\": 2 }\n",
            "= H { \"a\".\"b\": 1, a { b: 2 } }\n",
            "= H { \"a/\" { \"b.c\": 1 }, \"a/\".\"b.c\": 2 }\n",
        ] {
            let groups = parse_heading_groups(rejected);
            assert!(
                groups.is_empty(),
                "{rejected:?} should be rejected as tail groups, got {groups:?}"
            );
        }
    }

    #[test]
    fn quoted_numeric_and_keyword_keys_stay_unsplit_in_tail_validity() {
        for valid in [
            "= H { \"a.b\": 1, a: 2 }\n",
            "= H { 1.0: 1, a: 2 }\n",
            "= H { \"a.b\": 1, a.b: 2 }\n",
            "= H { a.b: 1, a.c: 2 }\n",
            "= H { a.b: 1, a { c: 2 } }\n",
            "= H { true: 1, a: 2 }\n",
            "= H ::meta(\"a.b\": 1, a: 2)\n",
            "= H ::meta(1.0: 1, a: 2)\n",
            "= H ::meta(<$ns.type> { a: 1 }, <$float(1.5)>.b: 2)\n",
            "= H { \"path/\".\"path/\".\"file.ext\": 1, \"path/\".\"other\": 2 }\n",
            "= H { \"a.b\".\"c\": 1, a.b: 2 }\n",
            "= H { \"a\".\"b\" { c: 1 }, a.b.d: 2 }\n",
        ] {
            let groups = parse_heading_groups(valid);
            assert!(
                !groups.is_empty() && is_valid_tail_group_list(&groups),
                "{valid:?} should stay valid tail groups"
            );
        }
    }
}
