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

fn map_entry_key(node: &SyntaxNode) -> Option<String> {
    let has_colon = node.children_with_tokens().any(|e| e.kind() == K::COLON);
    if !has_colon {
        return None;
    }
    let raw: String = node
        .children_with_tokens()
        .take_while(|e| e.kind() != K::COLON)
        .filter(|e| !e.kind().is_trivia())
        .map(|e| e.to_string())
        .collect();
    Some(unquote_key(&raw).unwrap_or(raw))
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
    let raw: String = node
        .children_with_tokens()
        .take_while(|e| e.kind() != K::L_BRACE)
        .filter(|e| !e.kind().is_trivia())
        .map(|e| e.to_string())
        .collect();
    if raw.is_empty() {
        return None;
    }
    if raw.starts_with('"') || raw.starts_with('\'') {
        return unquote_key(&raw).map(|unquoted| vec![unquoted]);
    }
    let segs: Vec<String> = raw.split('.').map(str::to_string).collect();
    if segs.iter().any(|s| s.is_empty()) {
        None
    } else {
        Some(segs)
    }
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
                K::MAP_ENTRY | K::SEQ_ITEM | K::SCOPE | K::ERROR | K::TOO_DEEP
            )
        })
        .collect();

    for (i, child) in entry_children.iter().enumerate() {
        match child.kind() {
            K::MAP_ENTRY => {
                let Some(key) = map_entry_key(child) else {
                    return false;
                };
                if !record_leaf(target, key) {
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
                K::MAP_ENTRY | K::SEQ_ITEM | K::SCOPE | K::ERROR | K::TOO_DEEP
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
            K::MAP_ENTRY => {
                if let Some(key) = map_entry_key(child)
                    && !record_leaf(&mut scope, key)
                {
                    return false;
                }
            }
            K::SCOPE => {
                if !validate_scope(child, &mut scope) {
                    return false;
                }
            }
            K::SEQ_ITEM => {}
            _ => return false,
        }
        if i + 1 < entry_children.len() && !has_entry_separator(child, &entry_children[i + 1]) {
            return false;
        }
    }
    true
}

fn validate_value_group(node: &SyntaxNode) -> bool {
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
                K::MAP_ENTRY | K::SEQ_ITEM | K::SCOPE | K::ERROR | K::TOO_DEEP
            )
        })
        .collect();

    for (i, child) in entry_children.iter().enumerate() {
        match child.kind() {
            K::ERROR => return false,
            K::MAP_ENTRY => {
                let Some(key) = map_entry_key(child) else {
                    return false;
                };
                if !record_leaf(&mut scope, key) {
                    return false;
                }
            }
            K::SCOPE => {
                if !validate_scope(child, &mut scope) {
                    return false;
                }
            }
            K::SEQ_ITEM => {
                let first_non_trivia = child.children_with_tokens().find(|e| !e.kind().is_trivia());
                match first_non_trivia {
                    Some(tomet_cst::SyntaxElement::Node(n))
                        if matches!(n.kind(), K::ARGS | K::INLINE_FORM | K::BLOCK_FORM) => {}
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
                K::VALUE_DATA => {
                    if !validate_value_group(&child) {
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
                K::VALUE_DATA => {
                    if !validate_value_group(&child) {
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
    let mut seen_value = false;
    let mut seen_id = false;

    for child in groups {
        match child.kind() {
            K::SIGIL | K::SECTION_HEADING | K::NAME | K::BODY => {}
            K::LIST
            | K::INLINE_FORM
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
            K::VALUE_DATA => {
                if seen_value || !validate_value_group(child) {
                    return false;
                }
                seen_value = true;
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
        .any(|g| matches!(g.kind(), K::ARGS | K::VALUE_DATA | K::ID_GROUP | K::CONNECT))
}
