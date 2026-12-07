//! Filling what is not there yet: the expressions and type slots of a value, replaced where they sit.

use super::mutate::{MutWalk, Sink, walk_mut};
use std::marker::PhantomData;
use tomet_ast::{Block, Document, Expression, Inline, Paragraph, Text, TypeSlot, Value};
use tomet_span::Span;

/// A node that stands where a value, a block or running text does, and is replaced, where it
/// stands, by a value that fills it: an [`Expression`] and a [`TypeSlot`]. What the value
/// becomes depends on the place, which is what [`Filling`] knows and its two callers do not.
trait Fillable: Sized {
    fn inline(inline: &Inline) -> Option<&Self>;
    fn block(block: &Block) -> Option<&Self>;
    fn value(value: &Value) -> Option<&Self>;
    fn span(&self) -> Span;
}

impl Fillable for Expression {
    fn inline(inline: &Inline) -> Option<&Self> {
        match inline {
            Inline::Expr(e) => Some(e),
            _ => None,
        }
    }
    fn block(block: &Block) -> Option<&Self> {
        match block {
            Block::Expr(e) => Some(e),
            _ => None,
        }
    }
    fn value(value: &Value) -> Option<&Self> {
        match value {
            Value::Expr(e) => Some(e),
            _ => None,
        }
    }
    fn span(&self) -> Span {
        self.span
    }
}

impl Fillable for TypeSlot {
    fn inline(inline: &Inline) -> Option<&Self> {
        match inline {
            Inline::TypeSlot(t) => Some(t),
            _ => None,
        }
    }
    fn block(block: &Block) -> Option<&Self> {
        match block {
            Block::TypeSlot(t) => Some(t),
            _ => None,
        }
    }
    fn value(value: &Value) -> Option<&Self> {
        match value {
            Value::TypeSlot(t) => Some(t),
            _ => None,
        }
    }
    fn span(&self) -> Span {
        self.span
    }
}

/// The sink of [`fill_exprs`] and [`fill_type_slots`]: what `fill` answers for a node of
/// kind `T`, as the place the node stands in takes it.
struct Filling<T, F> {
    fill: F,
    node: PhantomData<fn(&T)>,
}

impl<T: Fillable, F: FnMut(&T) -> Option<Value>> Filling<T, F> {
    /// What the node becomes in running text: the scalar text of its value, if it has any.
    fn text(&mut self, node: &T) -> Option<Text> {
        let filled = (self.fill)(node)?;
        let text = filled.as_scalar()?.text()?.into_owned();
        Some(Text::new(text, node.span()))
    }
}

impl<T: Fillable, F: FnMut(&T) -> Option<Value>> Sink for Filling<T, F> {
    fn inline(&mut self, inline: &mut Inline) {
        if let Some(node) = T::inline(inline)
            && let Some(text) = self.text(node)
        {
            *inline = Inline::Text(text);
        }
    }
    fn block(&mut self, block: &mut Block) {
        if let Some(node) = T::block(block)
            && let Some(text) = self.text(node)
        {
            let span = node.span();
            *block = Block::Paragraph(Paragraph::new(vec![Inline::Text(text)], span));
        }
    }
    fn value(&mut self, value: &mut Value) {
        if let Some(node) = T::value(value)
            && let Some(filled) = (self.fill)(node)
        {
            *value = filled;
        }
    }
}

fn fill_nodes<T: Fillable>(value: &mut Value, fill: impl FnMut(&T) -> Option<Value>) {
    MutWalk {
        sink: &mut Filling {
            fill,
            node: PhantomData,
        },
        connects: true,
    }
    .value(value);
}

fn fill_nodes_in_document<T: Fillable>(doc: &mut Document, fill: impl FnMut(&T) -> Option<Value>) {
    walk_mut(
        doc,
        &mut Filling {
            fill,
            node: PhantomData,
        },
        true,
    );
}

/// Replaces, in place, each expression under `value` that `fill` has a value for. It is shown
/// them in the order [`for_each_expr_in_value`](crate::for_each_expr_in_value) shows them, and an expression it answers
/// `None` for is left as written.
///
/// What the value becomes depends on where the expression sits, which is the one thing this
/// function knows:
///
/// - as a value (`(args)`, an entry of `{meta}`, a `[...]` value): the value itself, whatever type
///   it has;
/// - in running text: text, of the value's scalar text;
/// - as a block of its own: a paragraph of that text.
///
/// A value with no scalar text (a map, a list) has no place in text, so there the expression is
/// left as written too.
pub fn fill_exprs(value: &mut Value, fill: impl FnMut(&Expression) -> Option<Value>) {
    fill_nodes(value, fill);
}

/// [`fill_exprs`] for [`TypeSlot`]s: replaces, in place, each type slot under `value`
/// that `fill` has a value for, in the order [`for_each_type_slot_in_value`](crate::for_each_type_slot_in_value) shows them. A slot it
/// answers `None` for is left as written, and where the slot sits says what the value becomes: the
/// value itself as a value, its scalar text in running text and as a paragraph where the slot is
/// a block of its own, and no place in text for a value with no scalar text.
pub fn fill_type_slots(value: &mut Value, fill: impl FnMut(&TypeSlot) -> Option<Value>) {
    fill_nodes(value, fill);
}

/// [`fill_type_slots`] for a whole [`Document`]: replaces, in place, each type slot of its header and
/// its body that `fill` has a value for, in the order [`for_each_type_slot`](crate::for_each_type_slot) shows them, `::connect`s
/// included. What the value becomes depends on where the slot sits, as it does there.
pub fn fill_type_slots_in_document(
    doc: &mut Document,
    fill: impl FnMut(&TypeSlot) -> Option<Value>,
) {
    fill_nodes_in_document(doc, fill);
}
