//! The walkers that are [`walk`] with a filter: one `for_each_*` for each thing a document holds.

use super::node::{Node, Place, Visit, groups, walk, walk_node};
use tomet_ast::{
    Attribute, Block, Document, Element, Expression, Hole, Inline, List, ListItem, Section,
    TypeSlot, Value,
};

/// Visits every node of `doc` in document order, each before what it holds, wherever it sits:
/// running text, section titles, `::connect`s, and inside a [`Value`] (a tuple, a constructor, a
/// nested element, `[...]` blocks). It is the walk that skips nothing.
pub fn for_each_node(doc: &Document, mut f: impl FnMut(Node<'_>)) {
    let _ = walk(doc, &mut |node, _| {
        f(node);
        Visit::<()>::Descend
    });
}

/// Every node of `doc` that is part of what the document says: [`for_each_node`] without the
/// `::connect`s, which are metadata about their owner and not a part of the document (see
/// [`for_each_descendant`]). The element, list and section walkers are filters over this.
fn for_each_part(doc: &Document, mut f: impl FnMut(Node<'_>)) {
    let _ = walk(doc, &mut |node, place| {
        if place == Place::Connect {
            return Visit::<()>::Skip;
        }
        f(node);
        Visit::Descend
    });
}

/// Traverses all elements in `doc` in document order and executes `f` for each.
///
/// An element in a `::connect` is not reached.
pub fn for_each_element(doc: &Document, mut f: impl FnMut(&Element)) {
    for_each_part(doc, |node| {
        if let Some(el) = node.element() {
            f(el);
        }
    });
}

/// Traverses every [`Inline`] in `doc` in document order: paragraph content, section titles and
/// every `[content]`. An `Inline::Element` is itself passed to `f`, and then descended into.
pub fn for_each_inline(doc: &Document, mut f: impl FnMut(&Inline)) {
    for_each_part(doc, |node| {
        if let Node::Inline(inline) = node {
            f(inline);
        }
    });
}

/// Visits every [`ListItem`] in `doc`, in document order, at any depth: a list item is not an
/// [`Element`], so [`for_each_element`] never passes one.
pub fn for_each_list_item(doc: &Document, mut f: impl FnMut(&ListItem)) {
    for_each_part(doc, |node| {
        if let Node::Item(item) = node {
            f(item);
        }
    });
}

/// Visits every [`List`] in `doc`, in document order: those standing as a block, wherever the
/// block is, and the ones nested in a list item.
pub fn for_each_list(doc: &Document, mut f: impl FnMut(&List)) {
    for_each_part(doc, |node| {
        if let Some(list) = node.list() {
            f(list);
        }
    });
}

/// Visits every [`Section`] in `doc`, in document order, including ones nested under another
/// section's body or in an element's content: a heading's own `::name(...)` connect is checked
/// against its `blocks` ([`for_each_descendant_in_blocks`]) the way an element's connect is
/// checked against its own content.
pub fn for_each_section(doc: &Document, mut f: impl FnMut(&Section)) {
    for_each_part(doc, |node| {
        if let Some(section) = node.section() {
            f(section);
        }
    });
}

/// Visits every [`Expression`] in `doc`, in document order, wherever it sits.
///
/// An expression is not an [`Element`], so the element walkers never pass one to their
/// visitor; this is the walker to ask for "every `{$ ... }` in the document".
pub fn for_each_expr(doc: &Document, mut f: impl FnMut(&Expression)) {
    for_each_node(doc, |node| {
        if let Some(expr) = node.expr() {
            f(expr);
        }
    });
}

/// Visits every [`TypeSlot`] in `doc`, in document order, wherever it sits: as a block, in
/// running text or as a value.
///
/// A type slot is not an [`Element`] either, so the element walkers never pass one to their
/// visitor.
pub fn for_each_type_slot(doc: &Document, mut f: impl FnMut(&TypeSlot)) {
    for_each_node(doc, |node| {
        if let Some(slot) = node.type_slot() {
            f(slot);
        }
    });
}

/// Visits every [`Attribute`] in `doc`, in document order, wherever it sits.
pub fn for_each_attribute(doc: &Document, mut f: impl FnMut(&Attribute)) {
    for_each_node(doc, |node| {
        if let Some(attribute) = node.attribute() {
            f(attribute);
        }
    });
}

/// Visits every [`Hole`] in `doc`, in document order, wherever it sits: as a block, in running
/// text, as an entry of a `{...}` group or as a value.
pub fn for_each_hole(doc: &Document, mut f: impl FnMut(&Hole)) {
    for_each_node(doc, |node| {
        if let Some(hole) = node.hole() {
            f(hole);
        }
    });
}

/// Visits every element a reader would find by scanning only the top of the document, in
/// document order: every `Block::Element`, and every `Inline::Element` sitting directly in a
/// `Block::Paragraph`'s own content (an element that shares its paragraph with other text is
/// still at the top; something nested inside another element is not).
///
/// This is the one place that decision lives. A caller that wants "the elements at the top of
/// this document" should call this instead of walking `doc.body` by hand. Attributes are in
/// `doc.header`.
#[deny(clippy::wildcard_enum_match_arm)]
pub fn for_each_top_level_element(doc: &Document, mut f: impl FnMut(&Element)) {
    for block in &doc.body {
        match block {
            Block::Element(el) => f(el),
            Block::Paragraph(p) => {
                for inline in &p.content {
                    if let Inline::Element(el) = inline {
                        f(el);
                    }
                }
            }
            Block::Section(_)
            | Block::List(_)
            | Block::Hole(_)
            | Block::Expr(_)
            | Block::TypeSlot(_) => {}
        }
    }
}

/// What a descendant walk shows `f`, given the nodes at its start. It leaves out three positions,
/// at every depth:
///
/// - `(args)`: an element embedded in an element's own `(args)` --
///   `@thing(icon: @doc.icon("x"))` -- describes `thing`, it is not part of what `thing` holds.
/// - the value of a `key: value` entry, for the same reason; only an element that is an entry of
///   `{value}` itself counts.
/// - a `::connect`: it is metadata about its owner, consumed only by the dedicated check that
///   understands the closed set of connect names. Feeding it through here would let `rule` in
///   `=[ h ]::rule(...)` reach the same classification a real element gets, which is the confusion
///   an element in a `::rule(...)` being reported as a disallowed *descendant* would be.
///
/// With `direct_only`, only the first level counts: an element is shown and not entered, a
/// paragraph is entered (its inline elements are direct), and nothing else is.
fn descendants<'a>(
    start: impl FnOnce(&mut dyn FnMut(Node<'a>, Place)),
    direct_only: bool,
    mut f: impl FnMut(Node<'a>),
) {
    let mut visit = |node: Node<'a>, place: Place| -> Visit<()> {
        if matches!(place, Place::Args | Place::PairValue | Place::Connect) {
            return Visit::Skip;
        }
        let is_target = matches!(node, Node::Item(_)) || node.element().is_some();
        if is_target {
            f(node);
            if direct_only {
                Visit::Skip
            } else {
                Visit::Descend
            }
        } else if direct_only && !matches!(node, Node::Block(Block::Paragraph(_))) {
            Visit::Skip
        } else {
            Visit::Descend
        }
    };
    start(&mut |node, place| {
        let _ = walk_node(node, place, &mut visit);
    });
}

/// What is nested in `el`: its `[content]` and the elements that are entries of its `{value}`.
/// With `direct_only`, only the first level.
///
/// Neither `el.args` nor `el.connects` is looked at; see `descendants` for why.
pub fn for_each_descendant(el: &Element, direct_only: bool, f: impl FnMut(Node<'_>)) {
    descendants(
        |g| groups(&el.data, el.content.as_deref(), g),
        direct_only,
        f,
    );
}

/// [`for_each_descendant`] for a list item: what is nested in its content and in its `{value}`
/// group, not its `sublist` and not its `(args)` marker.
pub fn for_each_descendant_of_item(item: &ListItem, direct_only: bool, f: impl FnMut(Node<'_>)) {
    descendants(
        |g| groups(&item.data, Some(&item.content), g),
        direct_only,
        f,
    );
}

/// Every descendant reachable from `blocks`, in document order: [`for_each_descendant`]'s own
/// `content` handling for any block sequence (a [`Section`]'s `blocks` has the same shape), so a
/// heading's own `::rule(...)` can check what sits *under* the heading.
pub fn for_each_descendant_in_blocks(blocks: &[Block], direct_only: bool, f: impl FnMut(Node<'_>)) {
    descendants(
        |g| {
            for block in blocks {
                g(Node::Block(block), Place::Content);
            }
        },
        direct_only,
        f,
    );
}

/// [`for_each_descendant_in_blocks`] for a list's own items: what a list's own `::rule(allow:...)`
/// checks against. `direct_only` means just the items themselves, not what is inside each one.
pub fn for_each_item_descendant(items: &[ListItem], direct_only: bool, f: impl FnMut(Node<'_>)) {
    descendants(
        |g| {
            for item in items {
                g(Node::Item(item), Place::Item);
            }
        },
        direct_only,
        f,
    );
}

/// Visits every [`Expression`] under `value`, in document order, wherever it sits: the value
/// itself, an element's `(args)` and `{meta}` entries, running text and blocks of a `[...]`.
///
/// Unlike [`for_each_descendant_in_blocks`] this goes into `(args)` and the values of
/// `key: value` entries, because here the question is "what is written anywhere in this value", and
/// not "what does this element hold". `::connect`s are reached, as [`for_each_node`] reaches them.
pub fn for_each_expr_in_value(value: &Value, mut f: impl FnMut(&Expression)) {
    let _ = walk_node(Node::Value(value), Place::Part, &mut |node, _| {
        if let Some(expr) = node.expr() {
            f(expr);
        }
        Visit::<()>::Descend
    });
}

/// [`for_each_expr_in_value`] for [`TypeSlot`]s: every one under `value`, in document
/// order, wherever it sits, `(args)`, the values of `key: value` entries and `::connect`s included.
pub fn for_each_type_slot_in_value(value: &Value, mut f: impl FnMut(&TypeSlot)) {
    let _ = walk_node(Node::Value(value), Place::Part, &mut |node, _| {
        if let Some(slot) = node.type_slot() {
            f(slot);
        }
        Visit::<()>::Descend
    });
}

/// Visits every [`Value::Constructor`] in `doc`, in document order, wherever it sits.
pub fn for_each_constructor(
    doc: &Document,
    mut f: impl FnMut(&str, &tomet_ast::Tuple, tomet_span::Span),
) {
    for_each_node(doc, |node| {
        if let Some((head, args, span)) = node.constructor() {
            f(head, args, span);
        }
    });
}

/// Visits every [`Value::Constructor`] under `value`, in document order, wherever it sits.
pub fn for_each_constructor_in_value(
    value: &Value,
    mut f: impl FnMut(&str, &tomet_ast::Tuple, tomet_span::Span),
) {
    let _ = walk_node(Node::Value(value), Place::Part, &mut |node, _| {
        if let Some((head, args, span)) = node.constructor() {
            f(head, args, span);
        }
        Visit::<()>::Descend
    });
}

/// Visits every [`Value::Constructor`] under `attribute`, in document order, wherever it sits.
pub fn for_each_constructor_in_attribute(
    attribute: &Attribute,
    mut f: impl FnMut(&str, &tomet_ast::Tuple, tomet_span::Span),
) {
    let _ = walk_node(Node::Attribute(attribute), Place::Header, &mut |node, _| {
        if let Some((head, args, span)) = node.constructor() {
            f(head, args, span);
        }
        Visit::<()>::Descend
    });
}

/// Visits every [`TypeSlot`] under `attribute`, in document order, wherever it sits.
pub fn for_each_type_slot_in_attribute(attribute: &Attribute, mut f: impl FnMut(&TypeSlot)) {
    let _ = walk_node(Node::Attribute(attribute), Place::Header, &mut |node, _| {
        if let Some(slot) = node.type_slot() {
            f(slot);
        }
        Visit::<()>::Descend
    });
}
