//! The values a group holds.
//!
//! Lowering of group values: `(args)` ([`lower_paren_value`]), `{value}`
//! ([`lower_value_group`]) and `#(id)` ([`lower_hash_id`]).
//! They fold CST nodes into AST values and groups without re-reading source text.

use crate::error::{Error, Result};
use crate::interp::unescape;
use crate::lower::error_node::lower_error;
use crate::lower::form::{LoweredSlot, lower_element_with, lower_slot, slot_of};
use crate::lower::groups::{lower_content, lower_embedded};
use tomet_ast::cotomet::NotDataReason;
use tomet_ast::{
    Block, Connect, Data, Declaration, Entry, EntryKey, Group, Id, Placement, Tuple, TupleEntry,
    Value,
};
use tomet_cst::{
    AstNode, CstSlot, CstSlotMark, SyntaxElement, SyntaxKind as K, SyntaxNode, SyntaxToken,
};
use tomet_tree::ElementExt;

/// Controls which AST value forms are admitted while lowering `(args)`,
/// `{value}`, and cotomet roots/scopes.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum DataPolicy {
    /// Admit all AST value variants (`Interp`, `Hole`, `TypeSeat`, `Blocks`).
    AllowAll,
    /// Admit type seats, holes, and blocks, but forbid `$` expressions in declarations.
    NoInterpInDecl,
    /// Admit only the 4 pure cotomet data variants (`Scalar`, `Tuple`, `Call`, `Element`).
    PureData { in_declaration: bool },
}

impl DataPolicy {
    fn interp_error(self) -> Option<&'static str> {
        match self {
            DataPolicy::AllowAll => None,
            DataPolicy::NoInterpInDecl
            | DataPolicy::PureData {
                in_declaration: true,
            } => Some("a declaration takes no expression"),
            DataPolicy::PureData {
                in_declaration: false,
            } => Some(NotDataReason::Interp.describe()),
        }
    }

    fn rejects_non_data(self) -> bool {
        matches!(self, DataPolicy::PureData { .. })
    }
}

pub(crate) fn duplicate_key_error(pos: usize, key: &str) -> Error {
    err(pos, format!("duplicate key `{key}`"))
}

fn err(pos: usize, message: impl Into<String>) -> Error {
    Error {
        message: message.into(),
        line: 0,
        column: 0,
        offset: pos,
    }
}

/// What [`lower_groups`] reads: the groups every node takes, before the node
/// that owns them claims the ones it accepts.
#[derive(Default)]
pub(crate) struct Groups {
    pub data: Data,
    pub content: Option<Vec<Block>>,
    pub id: Option<Id>,
    pub connects: Vec<Connect>,
    /// The nodes that wrote `data.args` and `data.value` so far, in the order they were read:
    /// what a later nameless connect clashes with, when it writes an entry a second time.
    pub args_writers: Vec<SyntaxNode>,
    pub value_writers: Vec<SyntaxNode>,
}

/// Lowers an `ARGS` node (`(...)`) into a [`Tuple`].
///
/// An empty `()` is `Tuple::new()`.
/// A single positional value `(x)` is a tuple with one unnamed entry (no unboxing).
pub(crate) fn lower_paren_value(
    node: &SyntaxNode,
    expand_dotted: bool,
    policy: DataPolicy,
) -> Result<Tuple> {
    let closed = node.children_with_tokens().any(|e| e.kind() == K::R_PAREN)
        || (node.children().any(|c| c.kind() == K::ERROR)
            && node.text().to_string().trim_end().ends_with(')'));
    let entry_children: Vec<SyntaxNode> = node
        .children()
        .filter(|c| matches!(c.kind(), K::MAP_ENTRY | K::SEQ_ITEM | K::SCOPE | K::ERROR))
        .collect();

    if entry_children.is_empty() {
        if closed {
            return Ok(Tuple::new().with_span(span_of(node)));
        } else {
            return Err(err(
                usize::from(node.text_range().end()),
                "expected a value",
            ));
        }
    }

    let entries = lower_tuple_entries_with(node, false, true, false, expand_dotted, policy)?;

    if !closed {
        return Err(err(usize::from(node.text_range().end()), "expected ')'"));
    }

    Ok(entries)
}

/// Lowers an `ID_GROUP` node (`#(id)`) into an [`Id`].
///
/// Deliberately narrower than [`lower_paren_value`]: an id is a single scalar.
pub(crate) fn lower_hash_id(node: &SyntaxNode) -> Result<Id> {
    let closed = node.children_with_tokens().any(|e| e.kind() == K::R_PAREN);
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
            if let SyntaxElement::Token(t) = elem {
                if !t.kind().is_trivia() && t.kind() != K::COMMENT {
                    tokens_inside.push(t);
                }
            } else if let SyntaxElement::Node(n) = elem {
                if matches!(n.kind(), K::CONTENT) {
                    let pos = usize::from(n.text_range().start());
                    return Err(err(pos, "expected an id"));
                }
                for t in n.descendants_with_tokens().filter_map(|e| e.into_token()) {
                    if !t.kind().is_trivia() && t.kind() != K::COMMENT {
                        tokens_inside.push(t);
                    }
                }
            }
        }
    }

    if tokens_inside.is_empty() {
        if node.children().any(|c| c.kind() == K::ERROR)
            && node.text().to_string().trim_end().ends_with(')')
        {
            let full = node.text().to_string();
            let trimmed = full.trim();
            if let Some(inner) = trimmed.strip_prefix("#(").and_then(|s| s.strip_suffix(')')) {
                let id = inner.trim();
                if !id.is_empty() {
                    return Ok(Id(id.to_string()));
                }
            }
        }
        let pos = if closed {
            let rparen = node
                .children_with_tokens()
                .find(|e| e.kind() == K::R_PAREN)
                .unwrap();
            usize::from(rparen.text_range().start())
        } else {
            usize::from(node.text_range().end())
        };
        return Err(err(pos, "expected an id"));
    }

    if tokens_inside.len() == 1 && tokens_inside[0].kind() == K::STRING_LITERAL {
        let t = &tokens_inside[0];
        let id = unescape_quoted_string(t.text(), usize::from(t.text_range().start()))?;
        if id.is_empty() {
            return Err(err(usize::from(t.text_range().start()), "expected an id"));
        }
        let has_error = node.children().any(|c| c.kind() == K::ERROR);
        if !closed && (!has_error || !node.text().to_string().trim_end().ends_with(')')) {
            return Err(err(usize::from(node.text_range().end()), "expected ')'"));
        }
        return Ok(Id(id));
    }

    let mut paren_depth = 0usize;
    let mut bracket_depth = 0usize;
    let mut brace_depth = 0usize;
    for t in &tokens_inside {
        match t.kind() {
            K::L_PAREN => paren_depth += 1,
            K::R_PAREN if paren_depth > 0 => paren_depth -= 1,
            K::L_BRACKET => bracket_depth += 1,
            K::R_BRACKET if bracket_depth > 0 => bracket_depth -= 1,
            K::L_BRACE => brace_depth += 1,
            K::R_BRACE if brace_depth > 0 => brace_depth -= 1,
            K::COMMA | K::R_BRACKET | K::R_BRACE | K::NEWLINE
                if paren_depth == 0 && bracket_depth == 0 && brace_depth == 0 =>
            {
                return Err(err(usize::from(t.text_range().start()), "expected an id"));
            }
            _ => {}
        }
    }

    let mut raw = String::new();
    for t in &tokens_inside {
        raw.push_str(t.text());
    }
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.starts_with("//") {
        return Err(err(
            usize::from(node.text_range().start()),
            "expected an id",
        ));
    }
    let has_error = node.children().any(|c| c.kind() == K::ERROR);
    if !closed && (!has_error || !node.text().to_string().trim_end().ends_with(')')) {
        return Err(err(usize::from(node.text_range().end()), "expected ')'"));
    }
    Ok(Id(trimmed.to_string()))
}

/// Lowers a `{...}` value group (`VALUE_DATA`) into a [`Group`].
pub(crate) fn lower_value_group(node: &SyntaxNode, policy: DataPolicy) -> Result<Group> {
    enum GroupSlot {
        Pair(String),
        Other(Entry),
    }

    let closed = node.children_with_tokens().any(|e| e.kind() == K::R_BRACE);
    let entry_children: Vec<SyntaxNode> = node
        .children()
        .filter(|c| matches!(c.kind(), K::MAP_ENTRY | K::SEQ_ITEM | K::SCOPE | K::ERROR))
        .collect();

    let mut scope = ScopeBuilder::new();
    let mut path_prefix = Vec::new();
    let mut slots: Vec<GroupSlot> = Vec::new();

    for (i, child) in entry_children.iter().enumerate() {
        match child.kind() {
            K::ERROR => return Err(lower_error(child)),
            K::MAP_ENTRY => {
                let (path, value, offset) = lower_map_entry_path(child, false, false, policy)?;
                let key = match path {
                    Some(EntryPath::Single(EntryKey::Name(key))) => key,
                    Some(EntryPath::Segments(segs)) => segs.join("."),
                    Some(EntryPath::Single(EntryKey::TypeSeat(_))) => {
                        return Err(err(
                            offset,
                            "a type seat cannot be a key in a '{...}' group; \
                             write it in '(args)' instead",
                        ));
                    }
                    None => {
                        return Err(err(
                            offset,
                            "a '{...}' group holds 'key: value' entries or elements; \
                             write a bare value in '(args)' instead",
                        ));
                    }
                };
                scope.insert_leaf(EntryKey::Name(key.clone()), value, &path_prefix, offset)?;
                slots.push(GroupSlot::Pair(key));
            }
            K::SCOPE => {
                let first_seg = lower_scope_entry(
                    child,
                    &mut scope,
                    &mut path_prefix,
                    true,
                    false,
                    false,
                    policy,
                )?;
                if !slots
                    .iter()
                    .any(|s| matches!(s, GroupSlot::Pair(existing) if existing == &first_seg))
                {
                    slots.push(GroupSlot::Pair(first_seg));
                }
            }
            K::SEQ_ITEM => {
                let first_non_trivia = child.children_with_tokens().find(|e| !e.kind().is_trivia());
                match first_non_trivia {
                    Some(SyntaxElement::Node(n)) if n.kind() == K::ARGS => {
                        let offset = usize::from(child.text_range().start());
                        return Err(err(
                            offset,
                            "a '{...}' group takes no nameless entry: write a named element, '@name(...)[...]', as an entry",
                        ));
                    }
                    Some(SyntaxElement::Node(n))
                        if matches!(n.kind(), K::INLINE_FORM | K::BLOCK_FORM) =>
                    {
                        let n_end = usize::from(n.text_range().end());
                        let mut trailing = child
                            .children_with_tokens()
                            .skip_while(|e| usize::from(e.text_range().start()) < n_end);
                        if let Some(t) = trailing.find(|e| !e.kind().is_trivia()) {
                            let pos = usize::from(t.text_range().start());
                            return Err(err(pos, "expected a value"));
                        }
                        if is_interpolation(&n)
                            && let Some(msg) = policy.interp_error()
                        {
                            return Err(err(usize::from(n.text_range().start()), msg));
                        }
                        let block = is_block_placed_in_group(&n);
                        let (value, _) = lower_embedded(&n, policy)?;
                        let entry = match value {
                            Value::Hole(mut hole) => {
                                if policy.rejects_non_data() {
                                    return Err(err(
                                        hole.span.start,
                                        NotDataReason::Hole.describe(),
                                    ));
                                }
                                if block {
                                    hole.placement = Placement::Block;
                                }
                                Entry::Hole(*hole)
                            }
                            Value::Element(element) => Entry::Element(if block {
                                (*element).with_placement(Placement::Block)
                            } else {
                                *element
                            }),
                            // A seat is a value, and a `{...}` group holds entries.
                            Value::TypeSeat(seat) => {
                                return Err(err(
                                    seat.span.start,
                                    if policy.rejects_non_data() {
                                        NotDataReason::TypeSeat.describe()
                                    } else {
                                        "a '{...}' group holds 'key: value' entries or elements, \
                                         not a type seat; write it as the value of a key \
                                         (`key: <$type>`) or in '(args)'"
                                    },
                                ));
                            }
                            _ => unreachable!("lower_embedded of an element node"),
                        };
                        slots.push(GroupSlot::Other(entry));
                    }
                    _ => {
                        let offset = usize::from(child.text_range().start());
                        return Err(err(
                            offset,
                            "a '{...}' group holds 'key: value' entries or elements; \
                             write a bare value in '(args)' instead",
                        ));
                    }
                }
            }
            _ => {}
        }

        if i + 1 < entry_children.len() {
            check_entry_separator(child, &entry_children[i + 1])?;
        }
    }
    if !closed {
        return Err(err(
            usize::from(node.text_range().start()),
            "unterminated '{', expected '}'",
        ));
    }

    let mut pairs: std::collections::HashMap<String, Value> =
        scope.into_named_values().into_iter().collect();
    let entries = slots
        .into_iter()
        .map(|slot| match slot {
            GroupSlot::Pair(name) => {
                let value = pairs
                    .remove(&name)
                    .expect("ScopeBuilder recorded every Pair key");
                Entry::Pair(name, value)
            }
            GroupSlot::Other(entry) => entry,
        })
        .collect();
    Ok(Group(entries))
}

/// Lowers a root value node from `parse_cst_value` into a single [`Value`].
///
/// Supports cotomet `name { ... }` scopes and bare dotted-key expansion.
pub(crate) fn lower_value(root: &SyntaxNode) -> Result<Value> {
    lower_value_with_policy(root, DataPolicy::AllowAll)
}

pub(crate) fn lower_value_with_policy(root: &SyntaxNode, policy: DataPolicy) -> Result<Value> {
    let has_entries = root
        .children()
        .any(|c| matches!(c.kind(), K::MAP_ENTRY | K::SEQ_ITEM | K::SCOPE | K::ERROR));
    if !has_entries {
        return Ok(Value::Tuple(Tuple::new()));
    }

    let tuple = lower_tuple_entries_with(root, false, true, false, true, policy)?;
    if tuple.len() == 1 && tuple.has_no_named() {
        return Ok(tuple.into_entries().next().unwrap().into_value());
    }
    Ok(Value::Tuple(tuple))
}

/// Lowers a CST root from `parse_cst_data_file` into `(header, body)`.
///
/// Enforces declaration placement at the top of the file, checks entry
/// separators, expands cotomet `name { ... }` scopes and bare dotted keys,
/// and applies `policy` to every value and declaration group.
pub(crate) fn lower_root_entries(
    root: &SyntaxNode,
    keyed_only: bool,
    policy: DataPolicy,
) -> Result<(Vec<Declaration>, Value)> {
    let decl_policy = match policy {
        DataPolicy::PureData { .. } => DataPolicy::PureData {
            in_declaration: true,
        },
        DataPolicy::AllowAll | DataPolicy::NoInterpInDecl => DataPolicy::NoInterpInDecl,
    };

    let mut header = Vec::new();
    let mut builder = ScopeBuilder::new();
    let mut path_prefix = Vec::new();
    let mut seen_body = false;
    let mut prev_body_node: Option<SyntaxNode> = None;
    let mut first_body_start: Option<usize> = None;
    let mut last_body_end = 0usize;

    for child in root.children() {
        match child.kind() {
            K::BLOCK_FORM if crate::lower::is_declaration(&child) => {
                if seen_body {
                    return Err(err(
                        usize::from(child.text_range().start()),
                        "a declaration belongs at the top of the file",
                    ));
                }
                header.push(crate::lower::lower_declaration_with(&child, decl_policy)?);
            }
            K::ERROR => {
                return Err(lower_error(&child));
            }
            K::MAP_ENTRY | K::SEQ_ITEM | K::SCOPE => {
                if let Some(prev) = &prev_body_node {
                    check_entry_separator(prev, &child)?;
                }
                let range = child.text_range();
                first_body_start.get_or_insert_with(|| usize::from(range.start()));
                last_body_end = usize::from(range.end());
                seen_body = true;
                lower_entry_node(
                    &child,
                    &mut builder,
                    &mut path_prefix,
                    keyed_only,
                    true,
                    false,
                    true,
                    policy,
                )?;
                prev_body_node = Some(child);
            }
            _ => {}
        }
    }

    if !seen_body {
        return Ok((header, Value::Tuple(Tuple::new())));
    }

    let body_span = if header.is_empty() {
        span_of(root)
    } else {
        tomet_span::Span::new(first_body_start.unwrap(), last_body_end)
    };
    let tuple = builder.finish(Some(body_span));
    let body = if !keyed_only && tuple.len() == 1 && tuple.has_no_named() {
        tuple.into_entries().next().unwrap().into_value()
    } else {
        Value::Tuple(tuple)
    };
    Ok((header, body))
}

/// Key path of a `MAP_ENTRY` or `SCOPE` before insertion into a [`ScopeBuilder`].
enum EntryPath {
    /// A single unsplit key (from a quoted key, numeric/keyword key, type seat, or `.tmt` entry).
    Single(EntryKey),
    /// Bare identifier segments split on `.` (`ui.markers.enable` -> `["ui", "markers", "enable"]`).
    Segments(Vec<String>),
}

/// Hierarchical entry builder that expands dotted keys and merges re-opened scopes
/// while rejecting duplicate leaf bindings and value-vs-scope conflicts.
struct ScopeBuilder {
    entries: Vec<(Option<EntryKey>, SlotValue)>,
    unnamed_count: usize,
    seen_named: bool,
}

enum SlotValue {
    Value {
        value: Value,
    },
    Scope {
        builder: ScopeBuilder,
        span: Option<tomet_span::Span>,
    },
}

fn as_position(name: &str) -> Option<usize> {
    let canonical = name == "0" || (!name.starts_with('0') && !name.is_empty());
    if canonical && name.bytes().all(|b| b.is_ascii_digit()) {
        name.parse().ok()
    } else {
        None
    }
}

fn format_segment(seg: &str) -> std::borrow::Cow<'_, str> {
    if seg.is_empty() || seg.contains(['.', ' ', '\t', '\n', '\r', '"', ':']) {
        std::borrow::Cow::Owned(format!("{seg:?}"))
    } else {
        std::borrow::Cow::Borrowed(seg)
    }
}

fn format_path(prefix: &[String], leaf: &str) -> String {
    if prefix.is_empty() {
        return leaf.to_string();
    }
    let mut out = String::new();
    for seg in prefix {
        if !out.is_empty() {
            out.push('.');
        }
        out.push_str(&format_segment(seg));
    }
    out.push('.');
    out.push_str(&format_segment(leaf));
    out
}

impl ScopeBuilder {
    fn new() -> Self {
        Self {
            entries: Vec::new(),
            unnamed_count: 0,
            seen_named: false,
        }
    }

    fn find_name(&self, name: &str) -> Option<usize> {
        let pos = as_position(name);
        let mut seen = 0usize;
        self.entries.iter().position(|(key, _)| match key {
            Some(EntryKey::Name(existing)) => existing == name,
            Some(EntryKey::TypeSeat(_)) => false,
            None => {
                seen += 1;
                pos == Some(seen - 1)
            }
        })
    }

    fn find_type_seat(&self, seat: &tomet_ast::TypeSeat) -> Option<usize> {
        self.entries.iter().position(
            |(key, _)| matches!(key, Some(EntryKey::TypeSeat(existing)) if existing == seat),
        )
    }

    fn insert_unnamed(&mut self, value: Value, offset: usize, keyed_only: bool) -> Result<()> {
        if keyed_only {
            return Err(err(offset, "expected 'key: value' entry, found bare value"));
        }
        if self.seen_named {
            return Err(err(
                offset,
                "a value without a name must come before the named ones",
            ));
        }
        let pos_name = self.unnamed_count.to_string();
        if self.find_name(&pos_name).is_some() {
            return Err(duplicate_key_error(offset, &pos_name));
        }
        self.unnamed_count += 1;
        self.entries.push((None, SlotValue::Value { value }));
        Ok(())
    }

    fn insert_leaf(
        &mut self,
        key: EntryKey,
        value: Value,
        prefix: &[String],
        offset: usize,
    ) -> Result<()> {
        self.seen_named = true;
        let existing = match &key {
            EntryKey::Name(name) => self.find_name(name),
            EntryKey::TypeSeat(seat) => self.find_type_seat(seat),
        };
        if let Some(idx) = existing {
            let display = match &key {
                EntryKey::Name(name) => format_path(prefix, name),
                EntryKey::TypeSeat(seat) => format_path(prefix, &seat.to_string()),
            };
            return Err(match self.entries[idx].1 {
                SlotValue::Value { .. } => duplicate_key_error(offset, &display),
                SlotValue::Scope { .. } => err(
                    offset,
                    format!("cannot bind `{display}` as a value: it was already opened as a scope"),
                ),
            });
        }
        self.entries.push((Some(key), SlotValue::Value { value }));
        Ok(())
    }

    fn open_scope(
        &mut self,
        name: &str,
        prefix: &[String],
        offset: usize,
        scope_span: Option<tomet_span::Span>,
    ) -> Result<&mut ScopeBuilder> {
        self.seen_named = true;
        if let Some(idx) = self.find_name(name) {
            let display = format_path(prefix, name);
            return match &mut self.entries[idx].1 {
                SlotValue::Scope { builder, span } => {
                    *span = None;
                    Ok(builder)
                }
                SlotValue::Value { .. } => Err(err(
                    offset,
                    format!("cannot open `{display}` as a scope: it is already bound to a value"),
                )),
            };
        }
        self.entries.push((
            Some(EntryKey::Name(name.to_string())),
            SlotValue::Scope {
                builder: ScopeBuilder::new(),
                span: scope_span,
            },
        ));
        let last = self.entries.len() - 1;
        match &mut self.entries[last].1 {
            SlotValue::Scope { builder, .. } => Ok(builder),
            SlotValue::Value { .. } => unreachable!(),
        }
    }

    fn insert_path(
        &mut self,
        path_prefix: &mut Vec<String>,
        path: Option<EntryPath>,
        value: Value,
        offset: usize,
        keyed_only: bool,
    ) -> Result<()> {
        match path {
            None => self.insert_unnamed(value, offset, keyed_only),
            Some(EntryPath::Single(key)) => self.insert_leaf(key, value, path_prefix, offset),
            Some(EntryPath::Segments(segs)) => {
                let mut cur = self;
                let pushed = segs.len() - 1;
                for seg in &segs[..pushed] {
                    cur = cur.open_scope(seg, path_prefix, offset, None)?;
                    path_prefix.push(seg.clone());
                }
                let res = cur.insert_leaf(
                    EntryKey::Name(segs[pushed].clone()),
                    value,
                    path_prefix,
                    offset,
                );
                path_prefix.truncate(path_prefix.len() - pushed);
                res
            }
        }
    }

    fn finish(self, span: Option<tomet_span::Span>) -> Tuple {
        let entries = self.entries.into_iter().map(|(key, slot)| {
            let value = match slot {
                SlotValue::Value { value } => value,
                SlotValue::Scope { builder, span } => Value::Tuple(builder.finish(span)),
            };
            match key {
                Some(EntryKey::Name(name)) => TupleEntry::named(name, value),
                Some(EntryKey::TypeSeat(seat)) => TupleEntry::type_seat(seat, value),
                None => TupleEntry::unnamed(value),
            }
        });
        let tuple = Tuple::try_from_entries(entries).expect("ScopeBuilder enforces distinct keys");
        match span {
            Some(s) => tuple.with_span(s),
            None => tuple,
        }
    }

    fn into_named_values(self) -> Vec<(String, Value)> {
        self.entries
            .into_iter()
            .map(|(key, slot)| {
                let Some(EntryKey::Name(name)) = key else {
                    unreachable!("lower_value_group ScopeBuilder holds only named entries")
                };
                let value = match slot {
                    SlotValue::Value { value } => value,
                    SlotValue::Scope { builder, span } => Value::Tuple(builder.finish(span)),
                };
                (name, value)
            })
            .collect()
    }
}

/// Lowers child `MAP_ENTRY`, `SEQ_ITEM`, and `SCOPE` nodes into a [`Tuple`].
fn lower_tuple_entries_with(
    node: &SyntaxNode,
    keyed_only: bool,
    require_separator: bool,
    raw_scalars: bool,
    expand_dotted: bool,
    policy: DataPolicy,
) -> Result<Tuple> {
    let mut builder = ScopeBuilder::new();
    let mut path_prefix = Vec::new();
    lower_entries_into(
        node,
        &mut builder,
        &mut path_prefix,
        keyed_only,
        require_separator,
        raw_scalars,
        expand_dotted,
        policy,
    )?;
    Ok(builder.finish(Some(span_of(node))))
}

#[allow(clippy::too_many_arguments)]
fn lower_entries_into(
    node: &SyntaxNode,
    builder: &mut ScopeBuilder,
    path_prefix: &mut Vec<String>,
    keyed_only: bool,
    require_separator: bool,
    raw_scalars: bool,
    expand_dotted: bool,
    policy: DataPolicy,
) -> Result<()> {
    let entry_children: Vec<SyntaxNode> = node
        .children()
        .filter(|c| matches!(c.kind(), K::MAP_ENTRY | K::SEQ_ITEM | K::SCOPE | K::ERROR))
        .collect();

    for (i, child) in entry_children.iter().enumerate() {
        if child.kind() == K::ERROR {
            if child.children_with_tokens().any(|e| e.kind() == K::COMMENT)
                && node.text().to_string().trim_end().ends_with(')')
            {
                continue;
            }
            return Err(lower_error(child));
        }

        lower_entry_node(
            child,
            builder,
            path_prefix,
            keyed_only,
            require_separator,
            raw_scalars,
            expand_dotted,
            policy,
        )?;

        if require_separator && i + 1 < entry_children.len() {
            check_entry_separator(child, &entry_children[i + 1])?;
        }
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn lower_entry_node(
    child: &SyntaxNode,
    builder: &mut ScopeBuilder,
    path_prefix: &mut Vec<String>,
    keyed_only: bool,
    require_separator: bool,
    raw_scalars: bool,
    expand_dotted: bool,
    policy: DataPolicy,
) -> Result<()> {
    match child.kind() {
        K::MAP_ENTRY => {
            let (path, value, offset) =
                lower_map_entry_path(child, raw_scalars, expand_dotted, policy)?;
            builder.insert_path(path_prefix, path, value, offset, keyed_only)?;
        }
        K::SEQ_ITEM => {
            let offset = usize::from(child.text_range().start());
            let val = lower_single_value_from_children(
                child.children_with_tokens(),
                raw_scalars,
                expand_dotted,
                offset,
                policy,
            )?;
            builder.insert_unnamed(val, offset, keyed_only)?;
        }
        K::SCOPE => {
            lower_scope_entry(
                child,
                builder,
                path_prefix,
                require_separator,
                raw_scalars,
                expand_dotted,
                policy,
            )?;
        }
        _ => {}
    }
    Ok(())
}

fn lower_scope_entry(
    child: &SyntaxNode,
    builder: &mut ScopeBuilder,
    path_prefix: &mut Vec<String>,
    require_separator: bool,
    raw_scalars: bool,
    expand_dotted: bool,
    policy: DataPolicy,
) -> Result<String> {
    let (path, offset) = lower_scope_head(child)?;
    let closed = child.children_with_tokens().any(|e| e.kind() == K::R_BRACE);
    let brace_span = if closed {
        scope_brace_span(child)
    } else {
        None
    };
    let saved_len = path_prefix.len();
    let (first_seg, target) = match path {
        EntryPath::Single(EntryKey::Name(name)) => {
            let next = builder.open_scope(&name, path_prefix, offset, brace_span)?;
            path_prefix.push(name.clone());
            (name, next)
        }
        EntryPath::Single(EntryKey::TypeSeat(_)) => {
            unreachable!("scopes never have type-seat heads")
        }
        EntryPath::Segments(segs) => {
            let first = segs[0].clone();
            let mut cur = &mut *builder;
            let last_idx = segs.len() - 1;
            for (idx, seg) in segs.into_iter().enumerate() {
                let span = if idx == last_idx { brace_span } else { None };
                cur = cur.open_scope(&seg, path_prefix, offset, span)?;
                path_prefix.push(seg);
            }
            (first, cur)
        }
    };
    let res = lower_entries_into(
        child,
        target,
        path_prefix,
        true,
        require_separator,
        raw_scalars,
        expand_dotted,
        policy,
    );
    path_prefix.truncate(saved_len);
    res?;
    if !closed {
        let brace_pos = child
            .children_with_tokens()
            .find(|e| e.kind() == K::L_BRACE)
            .map_or(offset, |e| usize::from(e.text_range().start()));
        return Err(err(brace_pos, "unterminated '{', expected '}'"));
    }
    Ok(first_seg)
}

fn check_entry_separator(prev: &SyntaxNode, next: &SyntaxNode) -> Result<()> {
    let mut has_sep = false;
    let mut cur = prev.last_token().and_then(|t| t.next_token());
    let next_start = usize::from(next.text_range().start());
    while let Some(t) = cur {
        if usize::from(t.text_range().start()) >= next_start {
            break;
        }
        if t.kind() == K::COMMA || t.kind() == K::NEWLINE {
            has_sep = true;
            break;
        }
        cur = t.next_token();
    }
    if !has_sep {
        return Err(err(next_start, "expected ',' or a newline between entries"));
    }
    Ok(())
}

fn scope_brace_span(node: &SyntaxNode) -> Option<tomet_span::Span> {
    let l = node
        .children_with_tokens()
        .find(|e| e.kind() == K::L_BRACE)?;
    let r = node
        .children_with_tokens()
        .find(|e| e.kind() == K::R_BRACE)?;
    Some(tomet_span::Span::new(
        usize::from(l.text_range().start()),
        usize::from(r.text_range().end()),
    ))
}

/// Extracts the key path segments of a `SCOPE` node head (`a.b` -> `["a", "b"]`, `"a.b"` -> `["a.b"]`).
pub(crate) fn scope_head_segments(node: &SyntaxNode) -> Result<Vec<String>> {
    let (path, _) = lower_scope_head(node)?;
    Ok(match path {
        EntryPath::Single(EntryKey::Name(name)) => vec![name],
        EntryPath::Segments(segs) => segs,
        EntryPath::Single(EntryKey::TypeSeat(_)) => {
            unreachable!("scopes never have type-seat heads")
        }
    })
}

fn lower_scope_head(node: &SyntaxNode) -> Result<(EntryPath, usize)> {
    let start = usize::from(node.text_range().start());
    let head = node
        .children_with_tokens()
        .filter_map(|e| e.into_token())
        .find(|t| !t.kind().is_trivia())
        .ok_or_else(|| crate::lower::unsupported("a scope without a name"))?;
    if head.kind() == K::STRING_LITERAL {
        let offset = usize::from(head.text_range().start());
        let unescaped = unescape_quoted_string(head.text(), offset)?;
        if unescaped.is_empty() {
            return Err(err(offset, "a quoted key must not be empty"));
        }
        Ok((EntryPath::Single(EntryKey::Name(unescaped)), start))
    } else {
        let raw = head.text();
        let path = if raw.contains('.') {
            EntryPath::Segments(raw.split('.').map(str::to_string).collect())
        } else {
            EntryPath::Single(EntryKey::Name(raw.to_string()))
        };
        Ok((path, start))
    }
}

/// Lowers one `MAP_ENTRY` node into `(key, value, offset)` without splitting dotted keys.
pub(crate) fn lower_map_entry(
    node: &SyntaxNode,
    raw_scalars: bool,
) -> Result<(Option<EntryKey>, Value, usize)> {
    let (path, value, offset) =
        lower_map_entry_path(node, raw_scalars, false, DataPolicy::AllowAll)?;
    let key = path.map(|p| match p {
        EntryPath::Single(k) => k,
        EntryPath::Segments(segs) => EntryKey::Name(segs.join(".")),
    });
    Ok((key, value, offset))
}

/// Lowers one `MAP_ENTRY` node into `(path, value, offset)`.
fn lower_map_entry_path(
    node: &SyntaxNode,
    raw_scalars: bool,
    expand_dotted: bool,
    policy: DataPolicy,
) -> Result<(Option<EntryPath>, Value, usize)> {
    let start = usize::from(node.text_range().start());
    let colon = node.children_with_tokens().find(|e| e.kind() == K::COLON);
    let Some(colon) = colon else {
        let val = lower_single_value_from_children(
            node.children_with_tokens(),
            raw_scalars,
            expand_dotted,
            start,
            policy,
        )?;
        return Ok((None, val, start));
    };

    let colon_start = usize::from(colon.text_range().start());
    let colon_token = colon.as_token().unwrap();

    let mut key_tokens: Vec<SyntaxToken> = Vec::new();
    for elem in node.children_with_tokens() {
        if elem.kind() == K::COLON {
            break;
        }
        if let SyntaxElement::Token(t) = elem {
            if !t.kind().is_trivia() {
                key_tokens.push(t);
            }
        } else if let SyntaxElement::Node(n) = elem {
            for t in n.descendants_with_tokens().filter_map(|e| e.into_token()) {
                if !t.kind().is_trivia() {
                    key_tokens.push(t);
                }
            }
        }
    }

    let is_scheme_uri = key_tokens.len() == 1
        && key_tokens[0].kind() != K::STRING_LITERAL
        && usize::from(key_tokens[0].text_range().end()) == colon_start
        && colon_token.next_token().is_some_and(|t| {
            usize::from(t.text_range().start()) == colon_start + 1
                && (t.text().starts_with("//")
                    || (t.text() == "/"
                        && t.next_token().is_some_and(|t2| {
                            t2.text().starts_with('/')
                                && usize::from(t2.text_range().start()) == colon_start + 2
                        })))
        });

    if is_scheme_uri {
        let text = node.text().to_string();
        let trimmed = text.trim();
        return Ok((
            None,
            Value::Scalar(tomet_scalar::Scalar::Text(trimmed.to_string())),
            start,
        ));
    }

    let slot_before_colon = node
        .children_with_tokens()
        .take_while(|e| e.kind() != K::COLON)
        .find_map(|e| e.into_node().filter(|n| n.kind() == K::SLOT));

    let key = if let Some(slot_node) = slot_before_colon
        && CstSlot::cast(slot_node.clone()).is_some_and(|s| s.mark() == CstSlotMark::TypeSeat)
    {
        if policy.rejects_non_data() {
            return Err(err(
                usize::from(slot_node.text_range().start()),
                NotDataReason::TypeSeatKey.describe(),
            ));
        }
        Some(EntryPath::Single(EntryKey::TypeSeat(
            crate::interp::lower_type_seat(&slot_node)?,
        )))
    } else {
        if key_tokens.iter().any(|t| t.kind() == K::DOLLAR) {
            return Err(err(start, "an expression cannot be a key"));
        }

        if key_tokens.is_empty() {
            None
        } else if key_tokens[0].kind() == K::STRING_LITERAL {
            let token = &key_tokens[0];
            let offset = usize::from(token.text_range().start());
            let unescaped = unescape_quoted_string(token.text(), offset)?;
            if unescaped.is_empty() {
                return Err(err(offset, "a quoted key must not be empty"));
            }
            Some(EntryPath::Single(EntryKey::Name(unescaped)))
        } else if expand_dotted && key_tokens.len() == 1 && key_tokens[0].kind() == K::IDENT {
            let raw = key_tokens[0].text();
            if raw.contains('.') {
                Some(EntryPath::Segments(
                    raw.split('.').map(str::to_string).collect(),
                ))
            } else {
                Some(EntryPath::Single(EntryKey::Name(raw.to_string())))
            }
        } else {
            let mut k = String::new();
            for t in &key_tokens {
                k.push_str(t.text());
            }
            let trimmed = k.trim();
            (!trimmed.is_empty()).then(|| EntryPath::Single(EntryKey::Name(trimmed.to_string())))
        }
    };

    let elements_after_colon: Vec<SyntaxElement> = node
        .children_with_tokens()
        .skip_while(|e| e.kind() != K::COLON)
        .skip(1)
        .collect();

    let fallback_offset = usize::from(colon.text_range().end());
    let value = lower_single_value_from_children(
        elements_after_colon,
        raw_scalars,
        expand_dotted,
        fallback_offset,
        policy,
    )?;
    Ok((key, value, start))
}

fn check_non_data_node(n: &SyntaxNode, policy: DataPolicy) -> Result<()> {
    match n.kind() {
        K::CONTENT if policy.rejects_non_data() => Err(err(
            usize::from(n.text_range().start()),
            NotDataReason::Blocks.describe(),
        )),
        K::INTERP_EXPR => {
            if let Some(msg) = policy.interp_error() {
                return Err(err(usize::from(n.text_range().start()), msg));
            }
            Ok(())
        }
        K::INLINE_FORM | K::BLOCK_FORM => {
            if is_interpolation(n) {
                if let Some(msg) = policy.interp_error() {
                    return Err(err(usize::from(n.text_range().start()), msg));
                }
            } else if policy.rejects_non_data()
                && let Some(slot) = slot_of(n)
            {
                let cst = CstSlot::cast(slot.clone()).expect("a SLOT node");
                match cst.mark() {
                    CstSlotMark::Hole => {
                        return Err(err(
                            usize::from(slot.text_range().start()),
                            NotDataReason::Hole.describe(),
                        ));
                    }
                    CstSlotMark::TypeSeat => {
                        return Err(err(
                            usize::from(slot.text_range().start()),
                            NotDataReason::TypeSeat.describe(),
                        ));
                    }
                    CstSlotMark::NameTag => {}
                }
            }
            Ok(())
        }
        _ => Ok(()),
    }
}

/// Lowers a run of syntax elements representing a single value.
fn lower_single_value_from_children(
    elements: impl IntoIterator<Item = SyntaxElement>,
    raw_scalars: bool,
    expand_dotted: bool,
    fallback_offset: usize,
    policy: DataPolicy,
) -> Result<Value> {
    let elements: Vec<SyntaxElement> = elements.into_iter().collect();
    let mut non_trivia_indices: Vec<usize> = Vec::new();
    for (i, elem) in elements.iter().enumerate() {
        match elem {
            SyntaxElement::Token(t) if t.kind().is_trivia() => {}
            _ => non_trivia_indices.push(i),
        }
    }

    if non_trivia_indices.is_empty() {
        return Err(err(fallback_offset, "expected a value"));
    }

    let first = &elements[non_trivia_indices[0]];
    if matches!(first.kind(), K::COMMA | K::R_BRACKET | K::R_BRACE) {
        return Err(err(
            usize::from(first.text_range().start()),
            "expected a value",
        ));
    }
    if let Some(err_node) = first.as_node().filter(|n| n.kind() == K::ERROR) {
        return Err(lower_error(err_node));
    }

    if non_trivia_indices.len() >= 2 {
        let first = &elements[non_trivia_indices[0]];
        let second = &elements[non_trivia_indices[1]];
        if first.kind() == K::IDENT && second.kind() == K::ARGS {
            let name_token = first.as_token().unwrap();
            let args_elem = second;
            if name_token.text_range().end() == args_elem.text_range().start() {
                let name = name_token.text();
                let args_node = args_elem.as_node().unwrap();
                let raw_args = name == "string";
                let mut args = lower_call_args(args_node, raw_args, expand_dotted, policy)?;
                let start = usize::from(name_token.text_range().start());
                let end = usize::from(args_elem.text_range().end());
                args.set_span(tomet_span::Span::new(start, end));
                let call_val = resolve_call(name, args).map_err(|m| err(start, m))?;
                if non_trivia_indices.len() > 2 {
                    let next_elem = &elements[non_trivia_indices[2]];
                    let pos = usize::from(next_elem.text_range().start());
                    return Err(err(pos, "expected ',' or a newline between entries"));
                }
                return Ok(call_val);
            }
        }

        let is_standalone = match first {
            SyntaxElement::Token(t) => t.kind() == K::STRING_LITERAL,
            SyntaxElement::Node(n) => matches!(
                n.kind(),
                K::CONTENT | K::SLOT | K::INLINE_FORM | K::BLOCK_FORM | K::INTERP_EXPR | K::ARGS
            ),
        };
        if is_standalone {
            let next_elem = &elements[non_trivia_indices[1]];
            let pos = usize::from(next_elem.text_range().start());
            if matches!(next_elem.kind(), K::R_BRACE | K::R_BRACKET) {
                return Err(err(pos, "expected ')'"));
            }
            let is_expr = first.kind() == K::INTERP_EXPR
                || (first.kind() == K::INLINE_FORM
                    && first.as_node().is_some_and(is_interpolation));
            if is_expr && next_elem.kind() == K::COLON {
                return Err(err(
                    usize::from(first.text_range().start()),
                    "an expression cannot be a key",
                ));
            }
            if let Some(n) = first.as_node() {
                check_non_data_node(n, policy)?;
            }
            return Err(err(pos, "expected ',' or a newline between entries"));
        }
    }

    if non_trivia_indices.len() == 1 {
        let elem = &elements[non_trivia_indices[0]];
        match elem {
            SyntaxElement::Node(n) => match n.kind() {
                K::ERROR => return Err(lower_error(n)),
                K::CONTENT => {
                    check_non_data_node(n, policy)?;
                    return Ok(Value::Blocks(lower_content(n)?));
                }
                K::SLOT => {
                    return Ok(Value::Scalar(tomet_scalar::Scalar::Text(
                        n.text().to_string(),
                    )));
                }
                K::INLINE_FORM | K::BLOCK_FORM => {
                    check_non_data_node(n, policy)?;
                    return if is_interpolation(n) {
                        Ok(Value::Interp(crate::interp::lower_interpolation(n)?))
                    } else if let Some(slot) = slot_of(n) {
                        lower_slot(&slot).map(LoweredSlot::into_value)
                    } else {
                        Ok(Value::Element(Box::new(lower_element_with(n, policy)?)))
                    };
                }
                K::INTERP_EXPR => {
                    check_non_data_node(n, policy)?;
                    return Ok(Value::Interp(crate::interp::lower_interpolation(n)?));
                }
                // A bare `(a, b)` or `(a, k: v)` is a tuple: a value has no infix
                // arithmetic, so no parenthesis here can group anything.
                K::ARGS => {
                    return Ok(Value::Tuple(lower_paren_value(n, expand_dotted, policy)?));
                }
                _ => {}
            },
            SyntaxElement::Token(t) if t.kind() == K::STRING_LITERAL => {
                let start = usize::from(t.text_range().start());
                let s = unescape_quoted_string(t.text(), start)?;
                return Ok(Value::Scalar(tomet_scalar::Scalar::Text(s)));
            }
            _ => {}
        }
    }

    let first_idx = *non_trivia_indices.first().unwrap();
    let start = usize::from(elements[first_idx].text_range().start());
    let mut raw = String::new();
    let mut stopped_at = None;
    let mut paren_depth = 0usize;
    let mut bracket_depth = 0usize;
    let mut brace_depth = 0usize;
    for elem in &elements[first_idx..] {
        if elem.kind() == K::COMMENT {
            break;
        }
        if !elem.kind().is_trivia() {
            match elem.kind() {
                K::L_PAREN => paren_depth += 1,
                K::R_PAREN if paren_depth > 0 => paren_depth -= 1,
                K::L_BRACKET => bracket_depth += 1,
                K::R_BRACKET if bracket_depth > 0 => bracket_depth -= 1,
                K::L_BRACE => brace_depth += 1,
                K::R_BRACE if brace_depth > 0 => brace_depth -= 1,
                K::R_BRACKET | K::R_BRACE | K::R_PAREN | K::COMMA
                    if paren_depth == 0 && bracket_depth == 0 && brace_depth == 0 =>
                {
                    stopped_at = Some(elem);
                    break;
                }
                _ => {}
            }
        }
        raw.push_str(&elem.to_string());
    }
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(err(start, "expected a value"));
    }
    if let Some(stopped) = stopped_at {
        let pos = usize::from(stopped.text_range().start());
        if matches!(stopped.kind(), K::R_BRACKET | K::R_BRACE) {
            return Err(err(pos, "expected ')'"));
        }
        return Err(err(pos, "expected ',' or a newline between entries"));
    }
    if raw_scalars {
        Ok(Value::Scalar(tomet_scalar::Scalar::Text(
            trimmed.to_string(),
        )))
    } else {
        tomet_scalar::Scalar::from_bare(trimmed)
            .map(Value::from)
            .map_err(|m| err(start, m.to_string()))
    }
}

/// Lowers call arguments inside an `ARGS` node `(...)`.
fn lower_call_args(
    args_node: &SyntaxNode,
    raw_args: bool,
    expand_dotted: bool,
    policy: DataPolicy,
) -> Result<Tuple> {
    let closed = args_node
        .children_with_tokens()
        .any(|e| e.kind() == K::R_PAREN);
    if !closed {
        return Err(err(
            usize::from(args_node.text_range().end()),
            "expected ')'",
        ));
    }

    lower_tuple_entries_with(args_node, false, true, raw_args, expand_dotted, policy)
}

/// Unescapes a `"..."` string literal.
pub(crate) fn unescape_quoted_string(text: &str, offset: usize) -> Result<String> {
    let mut chars = text.chars();
    if chars.next() != Some('"') {
        return Err(err(offset, "expected '\"'"));
    }
    let mut out = String::new();
    let mut closed = false;
    while let Some(c) = chars.next() {
        if c == '"' {
            closed = true;
            break;
        }
        if c == '\\' {
            match chars.next() {
                Some(escaped) => out.push(unescape(escaped)),
                None => return Err(err(offset, "unterminated string")),
            }
        } else {
            out.push(c);
        }
    }
    if !closed {
        return Err(err(offset, "unterminated string"));
    }
    Ok(out)
}

/// Whether `node` is an interpolation: `{$ expr }` and `$(ref)` are an `INTERP_EXPR`, and
/// `$name(args)` is a sigil that opens with `$`.
pub(crate) fn is_interpolation(node: &SyntaxNode) -> bool {
    node.children().any(|n| n.kind() == K::INTERP_EXPR)
        || node
            .children()
            .find(|n| n.kind() == K::SIGIL)
            .and_then(|n| n.first_token())
            .is_some_and(|t| t.kind() == K::DOLLAR)
}

/// Whether an element inside a `{...}` group stands as a block on its own line.
fn is_block_placed_in_group(node: &SyntaxNode) -> bool {
    let mut at_start = false;
    let mut cur = node.first_token().and_then(|t| t.prev_token());
    loop {
        match cur {
            Some(t) if t.kind() == K::WHITESPACE => cur = t.prev_token(),
            Some(t) if t.kind() == K::NEWLINE => {
                at_start = true;
                break;
            }
            None => {
                at_start = true;
                break;
            }
            _ => break,
        }
    }
    if !at_start {
        return false;
    }
    let mut ends_line = false;
    let mut cur = node.last_token().and_then(|t| t.next_token());
    loop {
        match cur {
            Some(t) if t.kind() == K::WHITESPACE || t.kind() == K::COMMENT => cur = t.next_token(),
            Some(t) if t.kind() == K::NEWLINE => {
                ends_line = true;
                break;
            }
            None => {
                ends_line = true;
                break;
            }
            _ => break,
        }
    }
    ends_line
}

pub fn resolve_call(name: &str, args: Tuple) -> std::result::Result<Value, String> {
    match name {
        "string" => construct_string(&args),
        "int" => construct_int(&args),
        "float" => construct_float(&args),
        _ => Ok(Value::Call(name.to_string(), args)),
    }
}

fn at_most_one<'a>(name: &str, args: &'a Tuple) -> std::result::Result<Option<&'a Value>, String> {
    if !args.has_no_named() {
        return Err(format!("{name}() takes no named fields"));
    }
    if args.len() > 1 {
        return Err(format!("{name}() takes at most one argument"));
    }
    Ok(args.nth_unnamed(0))
}

fn construct_string(args: &Tuple) -> std::result::Result<Value, String> {
    use tomet_scalar::Scalar;
    let text = match at_most_one("string", args)? {
        None => String::new(),
        // A float with no finite value is the word `float(...)` was given to make it.
        Some(Value::Scalar(Scalar::Float(f))) if f.is_nan() => "nan".to_string(),
        Some(Value::Scalar(Scalar::Float(f))) if f.is_infinite() => {
            (if *f > 0.0 { "inf" } else { "-inf" }).to_string()
        }
        // What the scalar says; `none` says nothing, and `string(none)` is the text `none`.
        Some(Value::Scalar(s)) => s
            .text()
            .map(|text| text.into_owned())
            .unwrap_or_else(|| "none".to_string()),
        Some(other) => return Err(format!("string() takes a scalar, got {other:?}")),
    };
    Ok(Value::Scalar(Scalar::Text(text)))
}

fn construct_int(args: &Tuple) -> std::result::Result<Value, String> {
    use tomet_scalar::Scalar;
    match at_most_one("int", args)? {
        None => Ok(Value::Scalar(Scalar::Int(0))),
        Some(Value::Scalar(Scalar::Int(i))) => Ok(Value::Scalar(Scalar::Int(*i))),
        Some(Value::Scalar(Scalar::Float(f))) => {
            let f = *f;
            if f.is_finite() && f >= i64::MIN as f64 && f < i64::MAX as f64 {
                Ok(Value::Scalar(Scalar::Int(f.trunc() as i64)))
            } else {
                Err(format!("float `{f}` is out of range for a 64-bit integer"))
            }
        }
        Some(Value::Scalar(Scalar::Number(text))) => match text.parse::<f64>() {
            Ok(f) if f.is_finite() && f >= i64::MIN as f64 && f < i64::MAX as f64 => {
                Ok(Value::Scalar(Scalar::Int(f.trunc() as i64)))
            }
            _ => Err(format!(
                "number `{text}` is out of range for a 64-bit integer"
            )),
        },
        Some(Value::Scalar(Scalar::Text(s))) => s
            .trim()
            .parse::<i64>()
            .map(|i| Value::Scalar(Scalar::Int(i)))
            .map_err(|_| format!("int() cannot convert `{}` to an integer", s.trim())),
        Some(other) => Err(format!("int() takes a number or a string, got {other:?}")),
    }
}

fn construct_float(args: &Tuple) -> std::result::Result<Value, String> {
    use tomet_scalar::Scalar;
    match at_most_one("float", args)? {
        None => Ok(Value::Scalar(Scalar::Float(0.0))),
        Some(Value::Scalar(Scalar::Int(i))) => Ok(Value::Scalar(Scalar::Float(*i as f64))),
        Some(Value::Scalar(Scalar::Float(f))) => Ok(Value::Scalar(Scalar::Float(*f))),
        Some(Value::Scalar(Scalar::Number(text))) => match text.parse::<f64>() {
            Ok(f) if f.is_finite() => Ok(Value::Scalar(Scalar::Float(f))),
            _ => Err(format!("float `{text}` is out of range")),
        },
        Some(Value::Scalar(Scalar::Text(s))) => {
            let text = s.trim();
            let spells_non_finite = text
                .trim_start_matches(['+', '-'])
                .starts_with(|c: char| c.is_ascii_alphabetic());
            match text.parse::<f64>() {
                Ok(f) if f.is_finite() || spells_non_finite => Ok(Value::Scalar(Scalar::Float(f))),
                Ok(_) => Err(format!("float `{text}` is out of range")),
                Err(_) => Err(format!("float() cannot convert `{text}` to a float")),
            }
        }
        Some(other) => Err(format!("float() takes a number or a string, got {other:?}")),
    }
}

/// Where `node` is written: the span of a tuple that is read from it.
fn span_of(node: &SyntaxNode) -> tomet_span::Span {
    tomet_span::Span::new(
        usize::from(node.text_range().start()),
        usize::from(node.text_range().end()),
    )
}
