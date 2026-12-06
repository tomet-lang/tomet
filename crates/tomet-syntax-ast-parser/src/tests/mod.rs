//! The parser's unit tests, by topic.

mod comments;
mod connects;
mod cost;
mod document_declarations;
mod elements;
mod fences;
mod groups;
mod holes;
mod id;
mod inline;
mod interpolation;
mod limits;
mod lists;
mod nexus;
mod paragraphs;
mod scope;
mod sections;
mod slots;
mod thematic;
mod type_seats;
mod urls;
mod values;

use super::*;
use tomet_ast::{
    Block, Element, Group, Inline, InterpExpr, InterpExprKind, Name, Paragraph, Placement,
    SoftBreak, Tuple, TupleEntry, Value,
};
pub(crate) use tomet_cst_parser::parse_cst;
pub(crate) use tomet_scalar::Scalar;
use tomet_span::Span;

/// A `SoftBreak` for test expectations -- span never matters, `Span`'s
/// `PartialEq` always returns `true` (see its own doc comment).
fn sb() -> Inline {
    Inline::SoftBreak(SoftBreak {
        span: Span::dummy(),
    })
}

/// Wraps a flat inline sequence as `Element.content` (`Vec<Block>`) --
/// every fixture across these tests is just one paragraph's worth.
/// `wrap(vec![Inline::...])` stands for that one paragraph.
fn wrap(inlines: Vec<Inline>) -> Option<Vec<Block>> {
    Some(vec![Block::Paragraph(tomet_ast::Paragraph::new(
        inlines,
        Span::dummy(),
    ))])
}

/// The single paragraph's own `Vec<Inline>` inside `Element.content`
/// (`Vec<Block>`) -- for fixtures that want to assert on a flat
/// inline run.
fn first_para(blocks: &[Block]) -> &[Inline] {
    match blocks {
        [Block::Paragraph(p)] => &p.content,
        _ => panic!("expected a single paragraph, got {blocks:?}"),
    }
}

/// A list item's trailing `{value}` attrs, if any -- mirrors how
/// `Element::list_item` stores them under `value` as `Group::Data`.
fn item_attrs(item: &tomet_ast::ListItem) -> Option<Tuple> {
    item.data.value.as_ref().map(|v| v.as_data())
}
