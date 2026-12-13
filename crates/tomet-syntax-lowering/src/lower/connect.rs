//! Connects: `::name(...)`.
//!
//! Which are refused, which are the `#(x)` and `{a: 1}` of their owner written out, and how a
//! `{meta}` written more than once merges.
//!
//! Two tuples merge in one way ([`merge_tuples`]): entry by entry, by key, and an entry written on
//! both sides is an error unless both values are tuples, which merge by the same rule. An unnamed
//! entry's key is its position among the unnamed entries, so `(a)` and `(b)` clash at position 0
//! exactly as `(k: a)` and `(k: b)` clash at `k`.

use super::groups::lower_groups_with;
use super::nexus::require_primary_group;
use super::{name_of, range_of, unsupported};
use crate::element::{DataPolicy, EntryPath, Groups};
use crate::error::Result;
use crate::value::err;
use tomet_ast::{Bindings, Connect, EntryKey, Member, Scope, Tuple, Value};
use tomet_cst::{SyntaxKind as K, SyntaxNode};
use tomet_span::Span;

/// A connect is `::name(...)`, with a name: `:name(...)` is retired, because `:` only separates
/// `key: value`, and there is no connect without a name (`::{...}`, `::(...)`). The CST still
/// keeps both as a connect so that this can say what to write instead.
pub(super) fn refuse_malformed(node: &SyntaxNode) -> Result<()> {
    let colons = node
        .children_with_tokens()
        .take_while(|e| e.kind() == K::COLON)
        .count();
    let (start, _) = range_of(node);
    let written = node
        .children()
        .find(|n| n.kind() == K::NAME)
        .map(|n| n.text().to_string());
    let message = match written {
        None => "a connect has a name: write `::meta(...)` for what `{...}` holds, `::name(...)` \
                 otherwise"
            .to_string(),
        Some(_) if colons >= 2 => return Ok(()),
        Some(name) => format!(
            "a connect is written `::{name}(...)`, not `:{name}(...)`: `:` only separates `key: value`"
        ),
    };
    Err(err(start, message))
}

/// `::name(args){value}[content]`.
pub(super) fn lower_connect(node: &SyntaxNode, policy: DataPolicy) -> Result<Connect> {
    let (start, _) = range_of(node);
    let name = name_of(node).map_err(|_| unsupported("a connect without a name"))?;
    if node.children().any(|n| n.kind() == K::ID_GROUP) {
        return Err(err(
            start,
            "a `::connect` takes no `#(id)`: write the id of its owner before the first `::connect`",
        ));
    }
    let written = node
        .children()
        .find(|n| n.kind() == K::NAME)
        .map(|n| n.text().to_string())
        .unwrap_or_default();
    require_primary_group(node, &format!("::{written}"), start)?;
    let read = lower_groups_with(node, policy)?;
    let end = node
        .children()
        .map(|n| range_of(&n).1)
        .max()
        .unwrap_or(start + 1);
    Ok(Connect {
        name,
        data: read.data,
        content: read.content,
        span: Span::new(start, end),
    })
}

/// Merges `meta`, written by `writer` (a `{...}` group or a `::meta(...)`), into the `{meta}`
/// `read` already has. The two merge via [`merge_bindings`].
pub(super) fn merge_meta(read: &mut Groups, meta: Bindings, writer: &SyntaxNode) -> Result<()> {
    let merged = match read.data.meta.take() {
        None => meta,
        Some(first) => merge_bindings(
            &first,
            &meta,
            &mut Vec::new(),
            &Writers {
                earlier: &read.meta_writers,
                second: writer,
            },
        )?,
    };
    read.data.meta = Some(merged);
    read.meta_writers.push(writer.clone());
    Ok(())
}

/// `::id(x)` is the `#(x)` of its owner and `::meta(a: 1)` its `{a: 1}`, written out: the
/// sugars stand for these two connects (see the design in
/// `tmtroot/dev/design/nexus-brackets-and-singular-declarations.tmt`). Whether `node` was one
/// of them, and so read into `read` instead of being a connect of its own.
pub(super) fn desugar_connect(
    node: &SyntaxNode,
    read: &mut Groups,
    policy: DataPolicy,
) -> Result<bool> {
    let written = node
        .children()
        .find(|n| n.kind() == K::NAME)
        .map(|n| n.text().to_string())
        .unwrap_or_default();
    if written != "id" && written != "meta" {
        return Ok(false);
    }
    let connect = lower_connect(node, policy)?;
    let (at, _) = range_of(node);
    if connect.content.is_some() || connect.data.meta.is_some() {
        return Err(err(
            at,
            format!("`::{written}` takes its `(...)` only: write `::{written}(...)`"),
        ));
    }
    let args = connect.data.args.unwrap_or_default();
    if written == "id" {
        let id = if args.len() == 1 && args.has_no_bindings() {
            args.nth_unnamed(0)
                .and_then(Value::as_scalar)
                .and_then(|s| s.text())
        } else {
            None
        };
        let Some(id) = id.filter(|id| !id.is_empty()) else {
            return Err(err(at, "`::id` takes one id: write `::id(x)`"));
        };
        if read.id.is_some() {
            return Err(err(at, "an id is already written for this owner"));
        }
        read.id = Some(tomet_ast::Id(id.into_owned()));
    } else {
        if !args.has_no_items() {
            return Err(err(
                at,
                "`::meta` takes `key: value` pairs: write `::meta(a: 1)`",
            ));
        }
        let (_, bindings) = args.into_parts();
        merge_meta(read, bindings, node)?;
    }
    Ok(true)
}

/// `second` merged into `first`, both found at `path` from the groups being merged.
///
/// The entries of `first` stay where they were written, then come the entries only `second`
/// has. An entry both have is merged if both are [`Member::Scope`] (concatenating their opening
/// spans) or both are [`Value::Tuple`] values, and is an error otherwise: a key is written once.
fn merge_bindings(
    first: &Bindings,
    second: &Bindings,
    path: &mut Vec<String>,
    writers: &Writers,
) -> Result<Bindings> {
    let mut merged = Vec::with_capacity(first.len() + second.len());
    for (key, member) in first.entries() {
        let member = match second.get_by_key(key) {
            None => member.clone(),
            Some(other) => {
                path.push(key.to_string());
                let combined = match (member, other) {
                    (Member::Scope(ours), Member::Scope(theirs)) => {
                        let mut spans = ours.spans().to_vec();
                        spans.extend_from_slice(theirs.spans());
                        let inner = merge_bindings(ours.bindings(), theirs.bindings(), path, writers)?;
                        Member::Scope(Scope::from_bindings(inner).with_spans(spans))
                    }
                    (
                        Member::Value(Value::Tuple(ours)),
                        Member::Value(Value::Tuple(theirs)),
                    ) => Member::Value(Value::Tuple(merge_tuples(ours, theirs, path, writers)?)),
                    _ => return Err(writers.clash(path)),
                };
                path.pop();
                combined
            }
        };
        merged.push((key.clone(), member));
    }
    for (key, member) in second.entries() {
        if !first.contains_exact_key(key) {
            merged.push((key.clone(), member.clone()));
        }
    }
    Ok(Bindings::try_from_entries(merged).expect("merged keys are distinct"))
}

fn merge_tuples(
    first: &Tuple,
    second: &Tuple,
    path: &mut Vec<String>,
    writers: &Writers,
) -> Result<Tuple> {
    if !first.has_no_items() || !second.has_no_items() {
        let pos = "0".to_string();
        path.push(pos);
        return Err(writers.clash(path));
    }
    let bindings = merge_bindings(first.bindings(), second.bindings(), path, writers)?;
    Ok(Tuple::try_from_bindings(bindings).expect("merged keys are distinct"))
}

/// Who wrote the two tuples being merged: the nodes that wrote the first one, in the order
/// they were read, and the node that writes the second. Kept as nodes because a value has no
/// position; they are only looked into when a clash has to say where its two writers are.
struct Writers<'a> {
    earlier: &'a [SyntaxNode],
    second: &'a SyntaxNode,
}

impl Writers<'_> {
    /// The error for the entry at `path` being written twice: at the second writer, naming
    /// the place of the first.
    fn clash(&self, path: &[String]) -> crate::error::Error {
        let mut message = format!("duplicate key `{}`", path.join("."));
        if let Some(first) = self.earlier.iter().find_map(|node| entry_at(node, path)) {
            let (offset, _) = range_of(&first);
            if let Some(root) = first.ancestors().last() {
                let source = root.text().to_string();
                let at = tomet_position::LineIndex::new(&source).line_col(offset);
                message.push_str(&format!(": first written at {}:{}", at.line, at.column));
            }
        }
        let second = entry_at(self.second, path).unwrap_or_else(|| self.second.clone());
        err(range_of(&second).0, message)
    }
}

fn is_entry(node: &SyntaxNode) -> bool {
    matches!(node.kind(), K::NAMED_ENTRY | K::POSITIONAL_ENTRY | K::SCOPE)
}

fn match_segments(path: &[String], segs: &[String]) -> Option<usize> {
    (!segs.is_empty() && (path.starts_with(segs) || segs.starts_with(path)))
        .then(|| segs.len().min(path.len()))
}

/// The node of the entry at `path` in what `writer` wrote, if it wrote one there.
fn entry_at(within: &SyntaxNode, path: &[String]) -> Option<SyntaxNode> {
    if path.is_empty() {
        return Some(within.clone());
    }
    let holder = std::iter::once(within.clone())
        .chain(within.descendants())
        .find(|node| node.children().any(|child| is_entry(&child)))?;
    let mut unnamed_count = 0usize;
    for entry in holder.children().filter(is_entry) {
        let consumed = match entry.kind() {
            K::NAMED_ENTRY => {
                let entry_path =
                    crate::element::lower_map_entry_path(&entry, false, DataPolicy::AllowAll)
                        .ok()
                        .and_then(|(p, _, _)| p);
                match entry_path {
                    Some(EntryPath::Single(EntryKey::Name(name))) => match_segments(path, &[name]),
                    Some(EntryPath::Single(EntryKey::TypeSlot(slot))) => {
                        match_segments(path, &[slot.to_string()])
                    }
                    Some(EntryPath::Segments(segs)) => {
                        let names: Vec<String> = segs
                            .iter()
                            .map(|k| match k {
                                EntryKey::Name(n) => n.clone(),
                                EntryKey::TypeSlot(slot) => slot.to_string(),
                            })
                            .collect();
                        match_segments(path, &names)
                    }
                    None => {
                        let k = unnamed_count.to_string();
                        unnamed_count += 1;
                        match_segments(path, &[k])
                    }
                }
            }
            K::POSITIONAL_ENTRY => {
                let k = unnamed_count.to_string();
                unnamed_count += 1;
                match_segments(path, &[k])
            }
            K::SCOPE => crate::element::scope_head_segments(&entry)
                .ok()
                .and_then(|segs| match_segments(path, &segs)),
            _ => None,
        };
        if let Some(n) = consumed {
            if n == path.len() {
                return Some(entry);
            }
            if let Some(found) = entry_at(&entry, &path[n..]) {
                return Some(found);
            }
        }
    }
    None
}
