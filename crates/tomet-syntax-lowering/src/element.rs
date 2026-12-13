//! The values a group holds.
//!
//! Lowering of group values: `(args)` ([`lower_paren_value`]), `{meta}`
//! ([`lower_meta_group`]) and `#(id)` ([`lower_hash_id`]).
//! They fold CST nodes into AST values and groups without re-reading source text.

use crate::error::{Error, Result};
use crate::expr::unescape;
use crate::lower::error_node::lower_error;
use crate::lower::groups::lower_content;
use crate::lower::nexus::{LoweredSlot, lower_element_with, lower_slot, slot_of};
use tomet_ast::cotomet::NotDataReason;
use tomet_ast::{
    Attribute, Bindings, Block, Connect, Data, EntryKey, Id, Member, Scope, Tuple, Value,
};
use tomet_cst::{
    AstNode, CstSlot, CstSlotMark, SyntaxElement, SyntaxKind as K, SyntaxNode, SyntaxToken,
};

/// Controls which AST value forms are admitted while lowering `(args)`,
/// `{meta}`, and cotomet roots/scopes.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum DataPolicy {
    /// Admit all AST value variants (`Expr`, `Hole`, `TypeSlot`, `Blocks`).
    AllowAll,
    /// Admit type slots, holes, and blocks, but forbid `$` expressions in attributes.
    NoExprInAttr,
    /// Admit only the 4 pure cotomet data variants (`Scalar`, `Tuple`, `Constructor`, `Element`).
    PureData { in_attribute: bool },
}

impl DataPolicy {
    fn expr_error(self) -> Option<&'static str> {
        match self {
            DataPolicy::AllowAll => None,
            DataPolicy::NoExprInAttr | DataPolicy::PureData { in_attribute: true } => {
                Some("an attribute takes no expression")
            }
            DataPolicy::PureData {
                in_attribute: false,
            } => Some(NotDataReason::Expr.describe()),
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
    /// The nodes that wrote `data.meta` so far (`{...}` groups and `::meta(...)`), in the order
    /// they were read: what a later one clashes with, when it writes an entry a second time.
    pub meta_writers: Vec<SyntaxNode>,
}

/// Lowers an `ARGS` node (`(...)`) into a [`Tuple`].
///
/// An empty `()` is `Tuple::new()`.
/// A single positional value `(x)` is a tuple with one unnamed entry (no unboxing).
pub(crate) fn lower_paren_value(node: &SyntaxNode, policy: DataPolicy) -> Result<Tuple> {
    let closed = node.children_with_tokens().any(|e| e.kind() == K::R_PAREN)
        || (node.children().any(|c| c.kind() == K::ERROR)
            && node.text().to_string().trim_end().ends_with(')'));
    let entry_children: Vec<SyntaxNode> = node
        .children()
        .filter(|c| {
            matches!(
                c.kind(),
                K::NAMED_ENTRY | K::POSITIONAL_ENTRY | K::SCOPE | K::ERROR
            )
        })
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

    let entries = lower_tuple_entries_with(node, true, false, policy)?;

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

/// Lowers a `{...}` group (`META`) into [`Bindings`].
///
/// `{...}` is the sugar of `::meta(...)` (a hole's `{options}` is read the same way), and holds
/// what `::meta(...)` takes: `key: value` pairs and `key { ... }` scopes, nothing without a name.
pub(crate) fn lower_meta_group(node: &SyntaxNode, policy: DataPolicy) -> Result<Bindings> {
    let closed = node.children_with_tokens().any(|e| e.kind() == K::R_BRACE);
    let entry_children: Vec<SyntaxNode> = node
        .children()
        .filter(|c| {
            matches!(
                c.kind(),
                K::NAMED_ENTRY | K::POSITIONAL_ENTRY | K::SCOPE | K::ERROR
            )
        })
        .collect();

    let mut scope = ScopeBuilder::new(BuilderKind::Meta);
    let mut path_prefix = Vec::new();
    for (i, child) in entry_children.iter().enumerate() {
        match child.kind() {
            K::ERROR => return Err(lower_error(child)),
            K::NAMED_ENTRY => {
                let (path, value, offset) = lower_map_entry_path(child, false, policy)?;
                match &path {
                    Some(p) if p.contains_type_slot() => {
                        return Err(err(offset, META_NO_TYPE_SLOT_KEY));
                    }
                    Some(_) => {}
                    None => return Err(err(offset, META_TAKES_PAIRS)),
                }
                scope.insert_path(&mut path_prefix, path, value, offset)?;
            }
            K::SCOPE => {
                lower_scope_entry(child, &mut scope, &mut path_prefix, true, false, policy)?;
            }
            K::POSITIONAL_ENTRY => {
                if let Some(SyntaxElement::Node(n)) =
                    child.children_with_tokens().find(|e| !e.kind().is_trivia())
                    && n.kind() == K::EXPR
                    && let Some(msg) = policy.expr_error()
                {
                    return Err(err(usize::from(n.text_range().start()), msg));
                }
                return Err(err(
                    usize::from(child.text_range().start()),
                    META_TAKES_PAIRS,
                ));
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

    Ok(scope.finish_bindings())
}

/// What a `{...}` group says when it is given something without a name.
const META_TAKES_PAIRS: &str = "a '{...}' group holds 'key: value' pairs only: \
     give an element or a value a key (`key: @name(...)`), or write it in '(args)'";

/// What a `{...}` group says when a `<$type>` slot is used as a key, path segment, or scope head.
const META_NO_TYPE_SLOT_KEY: &str = "a type slot cannot be a key in a '{...}' group; \
     write it in '(args)' instead";

/// Lowers a root value node from `parse_cst_value` into a single [`Value`].
///
/// Supports `name { ... }` scopes and bare dotted-key expansion.
pub(crate) fn lower_value(root: &SyntaxNode) -> Result<Value> {
    lower_value_with_policy(root, DataPolicy::AllowAll)
}

pub(crate) fn lower_value_with_policy(root: &SyntaxNode, policy: DataPolicy) -> Result<Value> {
    let has_entries = root.children().any(|c| {
        matches!(
            c.kind(),
            K::NAMED_ENTRY | K::POSITIONAL_ENTRY | K::SCOPE | K::ERROR
        )
    });
    if !has_entries {
        return Ok(Value::Tuple(Tuple::new()));
    }

    let tuple = lower_tuple_entries_with(root, true, false, policy)?;
    if tuple.len() == 1 && tuple.has_no_bindings() {
        return Ok(tuple.into_unnamed().next().unwrap());
    }
    Ok(Value::Tuple(tuple))
}

/// Lowers a CST root from `parse_cst_data_file` into `(header, Scope)` (keyed-only document).
pub(crate) fn lower_root_scope(
    root: &SyntaxNode,
    policy: DataPolicy,
) -> Result<(Vec<Attribute>, Scope)> {
    let (header, builder, body_span) = lower_root_builder(root, BuilderKind::Scope, policy)?;
    let spans = body_span.into_iter().collect();
    Ok((header, builder.finish_scope(spans)))
}

/// Lowers a CST root from `parse_cst_data_file` into `(header, Member)`:
/// keyed entries/scopes (or empty) become [`Member::Scope`], while positional entries or a lone
/// value become [`Member::Value`].
pub(crate) fn lower_root_member(
    root: &SyntaxNode,
    policy: DataPolicy,
) -> Result<(Vec<Attribute>, Member)> {
    let has_positional = root.children().any(|c| c.kind() == K::POSITIONAL_ENTRY);
    if !has_positional {
        let (header, scope) = lower_root_scope(root, policy)?;
        return Ok((header, Member::Scope(scope)));
    }
    let (header, builder, body_span) = lower_root_builder(root, BuilderKind::Tuple, policy)?;
    let tuple = builder.finish_tuple(body_span);
    let value = if tuple.len() == 1 && tuple.has_no_bindings() {
        tuple.into_unnamed().next().unwrap()
    } else {
        Value::Tuple(tuple)
    };
    Ok((header, Member::Value(value)))
}

fn lower_root_builder(
    root: &SyntaxNode,
    kind: BuilderKind,
    policy: DataPolicy,
) -> Result<(Vec<Attribute>, ScopeBuilder, Option<tomet_span::Span>)> {
    let attr_policy = match policy {
        DataPolicy::PureData { .. } => DataPolicy::PureData { in_attribute: true },
        DataPolicy::AllowAll | DataPolicy::NoExprInAttr => DataPolicy::NoExprInAttr,
    };

    let mut header = Vec::new();
    let mut builder = ScopeBuilder::new(kind);
    let mut path_prefix = Vec::new();
    let mut seen_body = false;
    let mut prev_body_node: Option<SyntaxNode> = None;
    let mut first_body_start: Option<usize> = None;
    let mut last_body_end = 0usize;

    for child in root.children() {
        match child.kind() {
            K::BLOCK_NEXUS if crate::lower::is_attribute(&child) => {
                if seen_body {
                    return Err(err(
                        usize::from(child.text_range().start()),
                        "an attribute belongs at the top of the document",
                    ));
                }
                header.push(crate::lower::lower_attribute_with(&child, attr_policy)?);
            }
            K::ERROR => {
                return Err(lower_error(&child));
            }
            K::NAMED_ENTRY | K::POSITIONAL_ENTRY | K::SCOPE => {
                if let Some(prev) = &prev_body_node {
                    check_entry_separator(prev, &child)?;
                }
                let range = child.text_range();
                first_body_start.get_or_insert_with(|| usize::from(range.start()));
                last_body_end = usize::from(range.end());
                seen_body = true;
                lower_entry_node(&child, &mut builder, &mut path_prefix, true, false, policy)?;
                prev_body_node = Some(child);
            }
            _ => {}
        }
    }

    if !seen_body {
        return Ok((header, builder, None));
    }

    let body_span = if header.is_empty() {
        span_of(root)
    } else {
        tomet_span::Span::new(first_body_start.unwrap(), last_body_end)
    };
    Ok((header, builder, Some(body_span)))
}

/// Key path of a `NAMED_ENTRY` or `SCOPE` before insertion into a [`ScopeBuilder`].
pub(crate) enum EntryPath {
    /// A single unsplit key (from a quoted key, numeric/keyword key, or type slot).
    Single(EntryKey),
    /// Dotted key path segments (`ui.markers.enable`, `<$string>.enable`, `a.<$string>`).
    Segments(Vec<EntryKey>),
}

impl EntryPath {
    fn contains_type_slot(&self) -> bool {
        match self {
            EntryPath::Single(key) => matches!(key, EntryKey::TypeSlot(_)),
            EntryPath::Segments(segs) => {
                segs.iter().any(|key| matches!(key, EntryKey::TypeSlot(_)))
            }
        }
    }
}

/// What kind of container a [`ScopeBuilder`] is building.
#[derive(Clone, Copy, PartialEq, Eq)]
enum BuilderKind {
    /// A `Tuple`: accepts unnamed items first, then bindings; `"0"` == position 0;
    /// rejects numeric-key scopes.
    Tuple,
    /// A `Scope`: keyed-only; no positional items; numeric keys (and numeric-key scopes)
    /// are ordinary names.
    Scope,
    /// A `{...}` meta group: keyed-only; rejects positional `"0"` and numeric-key scopes.
    Meta,
}

/// Hierarchical entry builder that expands dotted keys and merges re-opened scopes
/// while rejecting duplicate leaf bindings and value-vs-scope conflicts.
struct ScopeBuilder {
    kind: BuilderKind,
    /// Whether this builder is a `{...}` meta group or nested inside one (rejects `TypeSlot` keys).
    in_meta: bool,
    items: Vec<Value>,
    bindings: Vec<(EntryKey, SlotValue)>,
    seen_named: bool,
}

enum SlotValue {
    Value(Value),
    Scope {
        builder: ScopeBuilder,
        spans: Vec<tomet_span::Span>,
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

fn entry_key_segment_string(key: &EntryKey) -> String {
    match key {
        EntryKey::Name(name) => name.clone(),
        EntryKey::TypeSlot(slot) => slot.to_string(),
    }
}

fn format_segment(seg: &str) -> std::borrow::Cow<'_, str> {
    if seg.starts_with("<$") && seg.ends_with('>') {
        std::borrow::Cow::Borrowed(seg)
    } else if seg.is_empty() || seg.contains(['.', ' ', '\t', '\n', '\r', '"', ':']) {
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
    fn new(kind: BuilderKind) -> Self {
        Self {
            kind,
            in_meta: kind == BuilderKind::Meta,
            items: Vec::new(),
            bindings: Vec::new(),
            seen_named: false,
        }
    }

    fn new_child(in_meta: bool) -> Self {
        Self {
            kind: BuilderKind::Scope,
            in_meta,
            items: Vec::new(),
            bindings: Vec::new(),
            seen_named: false,
        }
    }

    fn find_binding_name(&self, name: &str) -> Option<usize> {
        self.bindings
            .iter()
            .position(|(key, _)| key.as_name() == Some(name))
    }

    fn find_type_slot(&self, slot: &tomet_ast::TypeSlot) -> Option<usize> {
        self.bindings
            .iter()
            .position(|(key, _)| key.as_type_slot() == Some(slot))
    }

    fn insert_unnamed(&mut self, value: Value, offset: usize) -> Result<()> {
        match self.kind {
            BuilderKind::Scope => {
                return Err(err(offset, "expected 'key: value' entry, found bare value"));
            }
            BuilderKind::Meta => {
                return Err(err(offset, META_TAKES_PAIRS));
            }
            BuilderKind::Tuple => {}
        }
        if self.seen_named {
            return Err(err(
                offset,
                "a value without a name must come before the named ones",
            ));
        }
        let pos_name = self.items.len().to_string();
        if self.find_binding_name(&pos_name).is_some() {
            return Err(duplicate_key_error(offset, &pos_name));
        }
        self.items.push(value);
        Ok(())
    }

    fn insert_leaf(
        &mut self,
        key: EntryKey,
        value: Value,
        prefix: &[String],
        offset: usize,
    ) -> Result<()> {
        if self.in_meta && matches!(key, EntryKey::TypeSlot(_)) {
            return Err(err(offset, META_NO_TYPE_SLOT_KEY));
        }
        self.seen_named = true;
        if let EntryKey::Name(name) = &key {
            match self.kind {
                BuilderKind::Tuple => {
                    if let Some(pos) = as_position(name) {
                        if pos < self.items.len() {
                            return Err(duplicate_key_error(offset, &format_path(prefix, name)));
                        }
                        if pos == self.items.len() && self.bindings.is_empty() {
                            self.items.push(value);
                            return Ok(());
                        }
                    }
                }
                BuilderKind::Meta => {
                    if as_position(name) == Some(0) && self.bindings.is_empty() {
                        return Err(err(offset, META_TAKES_PAIRS));
                    }
                }
                BuilderKind::Scope => {}
            }
        }
        let existing = match &key {
            EntryKey::Name(name) => self.find_binding_name(name),
            EntryKey::TypeSlot(slot) => self.find_type_slot(slot),
        };
        if let Some(idx) = existing {
            let display = format_path(prefix, &entry_key_segment_string(&key));
            return Err(match self.bindings[idx].1 {
                SlotValue::Value(_) => duplicate_key_error(offset, &display),
                SlotValue::Scope { .. } => err(
                    offset,
                    format!("cannot bind `{display}` as a value: it was already opened as a scope"),
                ),
            });
        }
        self.bindings.push((key, SlotValue::Value(value)));
        Ok(())
    }

    fn open_scope(
        &mut self,
        key: EntryKey,
        prefix: &[String],
        offset: usize,
        scope_span: Option<tomet_span::Span>,
    ) -> Result<&mut ScopeBuilder> {
        if self.in_meta && matches!(key, EntryKey::TypeSlot(_)) {
            return Err(err(offset, META_NO_TYPE_SLOT_KEY));
        }
        self.seen_named = true;
        if let EntryKey::Name(name) = &key
            && as_position(name).is_some()
        {
            match self.kind {
                BuilderKind::Tuple => {
                    return Err(err(
                        offset,
                        format!("numeric key `{name}` cannot open a scope inside a tuple"),
                    ));
                }
                BuilderKind::Meta => {
                    return Err(err(
                        offset,
                        format!(
                            "numeric key `{name}` cannot open a scope inside a '{{...}}' meta group"
                        ),
                    ));
                }
                BuilderKind::Scope => {}
            }
        }
        let existing = match &key {
            EntryKey::Name(name) => self.find_binding_name(name),
            EntryKey::TypeSlot(slot) => self.find_type_slot(slot),
        };
        if let Some(idx) = existing {
            let display = format_path(prefix, &entry_key_segment_string(&key));
            return match &mut self.bindings[idx].1 {
                SlotValue::Scope { builder, spans } => {
                    if let Some(s) = scope_span {
                        spans.push(s);
                    }
                    Ok(builder)
                }
                SlotValue::Value(_) => Err(err(
                    offset,
                    format!("cannot open `{display}` as a scope: it is already bound to a value"),
                )),
            };
        }
        let in_meta = self.in_meta;
        self.bindings.push((
            key,
            SlotValue::Scope {
                builder: ScopeBuilder::new_child(in_meta),
                spans: scope_span.into_iter().collect(),
            },
        ));
        let last = self.bindings.len() - 1;
        match &mut self.bindings[last].1 {
            SlotValue::Scope { builder, .. } => Ok(builder),
            SlotValue::Value(_) => unreachable!(),
        }
    }

    fn insert_path(
        &mut self,
        path_prefix: &mut Vec<String>,
        path: Option<EntryPath>,
        value: Value,
        offset: usize,
    ) -> Result<()> {
        match path {
            None => self.insert_unnamed(value, offset),
            Some(EntryPath::Single(key)) => self.insert_leaf(key, value, path_prefix, offset),
            Some(EntryPath::Segments(mut segs)) => {
                let leaf = segs.pop().expect("EntryPath::Segments is non-empty");
                let pushed = segs.len();
                let mut cur = self;
                for seg in segs {
                    let seg_str = entry_key_segment_string(&seg);
                    cur = cur.open_scope(seg, path_prefix, offset, None)?;
                    path_prefix.push(seg_str);
                }
                let res = cur.insert_leaf(leaf, value, path_prefix, offset);
                path_prefix.truncate(path_prefix.len() - pushed);
                res
            }
        }
    }

    fn finish_bindings(self) -> Bindings {
        let entries = self.bindings.into_iter().map(|(key, slot)| {
            let member = match slot {
                SlotValue::Value(value) => Member::Value(value),
                SlotValue::Scope { builder, spans } => {
                    Member::Scope(builder.finish_scope(spans))
                }
            };
            (key, member)
        });
        Bindings::try_from_entries(entries).expect("ScopeBuilder enforces distinct keys")
    }

    fn finish_scope(self, spans: Vec<tomet_span::Span>) -> Scope {
        Scope::from_bindings(self.finish_bindings()).with_spans(spans)
    }

    fn finish_tuple(self, span: Option<tomet_span::Span>) -> Tuple {
        let items = self.items;
        let bindings = self.bindings.into_iter().map(|(key, slot)| {
            let member = match slot {
                SlotValue::Value(value) => Member::Value(value),
                SlotValue::Scope { builder, spans } => {
                    Member::Scope(builder.finish_scope(spans))
                }
            };
            (key, member)
        });
        let tuple =
            Tuple::try_from_parts(items, bindings).expect("ScopeBuilder enforces distinct keys");
        match span {
            Some(s) => tuple.with_span(s),
            None => tuple,
        }
    }
}

/// Lowers child `NAMED_ENTRY`, `POSITIONAL_ENTRY`, and `SCOPE` nodes into a [`Tuple`].
fn lower_tuple_entries_with(
    node: &SyntaxNode,
    require_separator: bool,
    raw_scalars: bool,
    policy: DataPolicy,
) -> Result<Tuple> {
    let mut builder = ScopeBuilder::new(BuilderKind::Tuple);
    let mut path_prefix = Vec::new();
    lower_entries_into(
        node,
        &mut builder,
        &mut path_prefix,
        require_separator,
        raw_scalars,
        policy,
    )?;
    Ok(builder.finish_tuple(Some(span_of(node))))
}

fn lower_entries_into(
    node: &SyntaxNode,
    builder: &mut ScopeBuilder,
    path_prefix: &mut Vec<String>,
    require_separator: bool,
    raw_scalars: bool,
    policy: DataPolicy,
) -> Result<()> {
    let entry_children: Vec<SyntaxNode> = node
        .children()
        .filter(|c| {
            matches!(
                c.kind(),
                K::NAMED_ENTRY | K::POSITIONAL_ENTRY | K::SCOPE | K::ERROR
            )
        })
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
            require_separator,
            raw_scalars,
            policy,
        )?;

        if require_separator && i + 1 < entry_children.len() {
            check_entry_separator(child, &entry_children[i + 1])?;
        }
    }
    Ok(())
}

fn lower_entry_node(
    child: &SyntaxNode,
    builder: &mut ScopeBuilder,
    path_prefix: &mut Vec<String>,
    require_separator: bool,
    raw_scalars: bool,
    policy: DataPolicy,
) -> Result<()> {
    match child.kind() {
        K::NAMED_ENTRY => {
            let (path, value, offset) = lower_map_entry_path(child, raw_scalars, policy)?;
            builder.insert_path(path_prefix, path, value, offset)?;
        }
        K::POSITIONAL_ENTRY => {
            let offset = usize::from(child.text_range().start());
            let val = lower_single_value_from_children(
                child.children_with_tokens(),
                raw_scalars,
                offset,
                policy,
            )?;
            builder.insert_unnamed(val, offset)?;
        }
        K::SCOPE => {
            lower_scope_entry(
                child,
                builder,
                path_prefix,
                require_separator,
                raw_scalars,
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
    policy: DataPolicy,
) -> Result<()> {
    let (path, offset) = lower_scope_head(child, policy)?;
    let closed = child.children_with_tokens().any(|e| e.kind() == K::R_BRACE);
    let brace_span = if closed {
        scope_brace_span(child)
    } else {
        None
    };
    let saved_len = path_prefix.len();
    let target = match path {
        EntryPath::Single(key) => {
            let seg_str = entry_key_segment_string(&key);
            let next = builder.open_scope(key, path_prefix, offset, brace_span)?;
            path_prefix.push(seg_str);
            next
        }
        EntryPath::Segments(segs) => {
            let mut cur = &mut *builder;
            let last_idx = segs.len() - 1;
            for (idx, seg) in segs.into_iter().enumerate() {
                let span = if idx == last_idx { brace_span } else { None };
                let seg_str = entry_key_segment_string(&seg);
                cur = cur.open_scope(seg, path_prefix, offset, span)?;
                path_prefix.push(seg_str);
            }
            cur
        }
    };
    let res = lower_entries_into(
        child,
        target,
        path_prefix,
        require_separator,
        raw_scalars,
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
    Ok(())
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

/// Extracts the key path segments of a `SCOPE` node head (`a.b` -> `["a", "b"]`, `"a.b"` -> `["a.b"]`,
/// `<$string>.sub` -> `["<$string>", "sub"]`).
pub(crate) fn scope_head_segments(node: &SyntaxNode) -> Result<Vec<String>> {
    let (path, _) = lower_scope_head(node, DataPolicy::AllowAll)?;
    Ok(match path {
        EntryPath::Single(key) => vec![entry_key_segment_string(&key)],
        EntryPath::Segments(segs) => segs.iter().map(entry_key_segment_string).collect(),
    })
}

/// Lowers non-trivia key-path elements containing at least one `K::SLOT` node
/// (e.g. `<$string>`, `<$string>.enable`, `a.<$string>`, `a.b.<$ns.type>.c`) into an [`EntryPath`].
fn lower_slot_key_path(
    elems: &[SyntaxElement],
    policy: DataPolicy,
    start: usize,
) -> Result<EntryPath> {
    let mut segs = Vec::new();
    for elem in elems {
        match elem {
            SyntaxElement::Node(n) if n.kind() == K::SLOT => {
                if !CstSlot::cast(n.clone()).is_some_and(|s| s.mark() == CstSlotMark::TypeSlot) {
                    return Err(err(
                        usize::from(n.text_range().start()),
                        "expected a type slot",
                    ));
                }
                if policy.rejects_non_data() {
                    return Err(err(
                        usize::from(n.text_range().start()),
                        NotDataReason::TypeSlotKey.describe(),
                    ));
                }
                segs.push(EntryKey::TypeSlot(crate::expr::lower_type_slot(n)?));
            }
            SyntaxElement::Token(t) if t.kind() == K::DOT => {}
            SyntaxElement::Token(t) if t.kind() == K::IDENT => {
                for part in t.text().split('.') {
                    if !part.is_empty() {
                        segs.push(EntryKey::Name(part.to_string()));
                    }
                }
            }
            SyntaxElement::Token(t)
                if matches!(
                    t.kind(),
                    K::TRUE_KW | K::FALSE_KW | K::NONE_KW | K::AUTO_KW
                ) =>
            {
                segs.push(EntryKey::Name(t.text().to_string()));
            }
            _ => return Err(err(start, "invalid key path")),
        }
    }
    if segs.len() == 1 {
        Ok(EntryPath::Single(segs.pop().unwrap()))
    } else if !segs.is_empty() {
        Ok(EntryPath::Segments(segs))
    } else {
        Err(err(start, "invalid key path"))
    }
}

fn lower_scope_head(node: &SyntaxNode, policy: DataPolicy) -> Result<(EntryPath, usize)> {
    let start = usize::from(node.text_range().start());
    let head_elems: Vec<SyntaxElement> = node
        .children_with_tokens()
        .take_while(|e| e.kind() != K::L_BRACE)
        .filter(|e| !e.kind().is_trivia())
        .collect();
    if head_elems.is_empty() {
        return Err(crate::lower::unsupported("a scope without a name"));
    }
    if head_elems.iter().any(|e| e.kind() == K::SLOT) {
        let path = lower_slot_key_path(&head_elems, policy, start)?;
        return Ok((path, start));
    }
    let head = head_elems
        .into_iter()
        .find_map(|e| e.into_token())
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
            EntryPath::Segments(
                raw.split('.')
                    .map(|s| EntryKey::Name(s.to_string()))
                    .collect(),
            )
        } else {
            EntryPath::Single(EntryKey::Name(raw.to_string()))
        };
        Ok((path, start))
    }
}

/// Lowers one `NAMED_ENTRY` node into `(path, value, offset)`.
pub(crate) fn lower_map_entry_path(
    node: &SyntaxNode,
    raw_scalars: bool,
    policy: DataPolicy,
) -> Result<(Option<EntryPath>, Value, usize)> {
    let start = usize::from(node.text_range().start());
    let colon = node.children_with_tokens().find(|e| e.kind() == K::COLON);
    let Some(colon) = colon else {
        let val = lower_single_value_from_children(
            node.children_with_tokens(),
            raw_scalars,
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

    let key_elems: Vec<SyntaxElement> = node
        .children_with_tokens()
        .take_while(|e| e.kind() != K::COLON)
        .filter(|e| !e.kind().is_trivia())
        .collect();

    let key = if key_elems.iter().any(|e| e.kind() == K::SLOT) {
        Some(lower_slot_key_path(&key_elems, policy, start)?)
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
        } else if key_tokens.len() == 1 && key_tokens[0].kind() == K::IDENT {
            let raw = key_tokens[0].text();
            if raw.contains('.') {
                Some(EntryPath::Segments(
                    raw.split('.')
                        .map(|s| EntryKey::Name(s.to_string()))
                        .collect(),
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
        K::EXPR => {
            if let Some(msg) = policy.expr_error() {
                return Err(err(usize::from(n.text_range().start()), msg));
            }
            Ok(())
        }
        K::INLINE_NEXUS | K::BLOCK_NEXUS => {
            if policy.rejects_non_data()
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
                    CstSlotMark::TypeSlot => {
                        return Err(err(
                            usize::from(slot.text_range().start()),
                            NotDataReason::TypeSlot.describe(),
                        ));
                    }
                    CstSlotMark::Label => {}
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
                let mut args = lower_call_args(args_node, raw_args, policy)?;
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
                K::CONTENT | K::SLOT | K::INLINE_NEXUS | K::BLOCK_NEXUS | K::EXPR | K::ARGS
            ),
        };
        if is_standalone {
            let next_elem = &elements[non_trivia_indices[1]];
            let pos = usize::from(next_elem.text_range().start());
            if matches!(next_elem.kind(), K::R_BRACE | K::R_BRACKET) {
                return Err(err(pos, "expected ')'"));
            }
            if first.kind() == K::EXPR && next_elem.kind() == K::COLON {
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
                K::INLINE_NEXUS | K::BLOCK_NEXUS => {
                    check_non_data_node(n, policy)?;
                    return if let Some(slot) = slot_of(n) {
                        lower_slot(&slot).map(LoweredSlot::into_value)
                    } else {
                        Ok(Value::Element(Box::new(lower_element_with(n, policy)?)))
                    };
                }
                K::EXPR => {
                    check_non_data_node(n, policy)?;
                    return Ok(Value::Expr(crate::expr::lower_expr(n)?));
                }
                // A bare `(a, b)` or `(a, k: v)` is a tuple: a value has no infix
                // arithmetic, so no parenthesis here can group anything.
                K::ARGS => {
                    return Ok(Value::Tuple(lower_paren_value(n, policy)?));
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
fn lower_call_args(args_node: &SyntaxNode, raw_args: bool, policy: DataPolicy) -> Result<Tuple> {
    let closed = args_node
        .children_with_tokens()
        .any(|e| e.kind() == K::R_PAREN);
    if !closed {
        return Err(err(
            usize::from(args_node.text_range().end()),
            "expected ')'",
        ));
    }

    lower_tuple_entries_with(args_node, true, raw_args, policy)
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

pub fn resolve_call(name: &str, args: Tuple) -> std::result::Result<Value, String> {
    match name {
        "string" => construct_string(&args),
        "int" => construct_int(&args),
        "float" => construct_float(&args),
        _ => Ok(Value::Constructor(name.to_string(), args)),
    }
}

fn at_most_one<'a>(name: &str, args: &'a Tuple) -> std::result::Result<Option<&'a Value>, String> {
    if !args.has_no_bindings() {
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
