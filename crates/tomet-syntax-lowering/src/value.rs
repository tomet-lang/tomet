//! Lowering for `Value`, `Scope`, `Member`, and `Document`: folds CST nodes into AST
//! [`Value`], [`Scope`], [`Member`], pure cotomet counterparts, or [`Document`].

use crate::element::DataPolicy;
use crate::error::{Error, Result};
use tomet_ast::{Document, Member, Scope, Value, cotomet};
use tomet_cst::SyntaxNode;

/// Lowers a CST root from `parse_cst_value` into an AST [`Value`].
pub fn lower_value(root: &SyntaxNode) -> Result<Value> {
    crate::lower::reject_too_deep(root)?;
    crate::element::lower_value(root)
}

/// Lowers a CST root from `parse_cst_value` into a pure 4-variant cotomet [`cotomet::Value`].
///
/// Rejects expressions, type slots (in value or key position), holes, and block content
/// with exact CST byte offsets.
pub fn lower_cotomet_value(root: &SyntaxNode) -> Result<cotomet::Value> {
    crate::lower::reject_too_deep(root)?;
    let val = crate::element::lower_value_with_policy(
        root,
        DataPolicy::PureData {
            in_attribute: false,
        },
    )?;
    Ok(cotomet::Value::try_from(val).expect("PureData policy rejects all non-data variants"))
}

/// Lowers a CST root from `parse_cst_data_file` into a data [`Document<Scope>`]
/// (allowing expressions and type slots in the body).
pub fn lower_data_document(root: &SyntaxNode, src: &str) -> Result<Document<Scope>> {
    crate::lower::reject_too_deep(root).map_err(|e| e.located_in(src))?;
    let (header, body) = crate::element::lower_root_scope(root, DataPolicy::AllowAll)
        .map_err(|e| e.located_in(src))?;
    Ok(Document::new(
        header,
        body,
        tomet_span::Span::new(0, src.len()),
    ))
}

/// Lowers a CST root from `parse_cst_data_file` into a [`Document<Member>`], accepting
/// optional leading `::attribute` headers followed by keyed entries/scopes ([`Member::Scope`])
/// or a lone/positional value ([`Member::Value`]).
pub fn lower_data_document_or_value(root: &SyntaxNode, src: &str) -> Result<Document<Member>> {
    crate::lower::reject_too_deep(root).map_err(|e| e.located_in(src))?;
    let (header, body) = crate::element::lower_root_member(root, DataPolicy::AllowAll)
        .map_err(|e| e.located_in(src))?;
    Ok(Document::new(
        header,
        body,
        tomet_span::Span::new(0, src.len()),
    ))
}

/// Lowers a CST root from `parse_cst_data_file` into a pure cotomet [`cotomet::Document`]
/// (`Document<cotomet::Scope>`).
///
/// Rejects expressions, type slots (in value or key position), holes, and block content
/// with exact source line and column.
pub fn lower_cotomet_document(root: &SyntaxNode, src: &str) -> Result<cotomet::Document> {
    crate::lower::reject_too_deep(root).map_err(|e| e.located_in(src))?;
    let (header, body) = crate::element::lower_root_scope(
        root,
        DataPolicy::PureData {
            in_attribute: false,
        },
    )
    .map_err(|e| e.located_in(src))?;
    let pure_body =
        cotomet::Scope::try_from(body).expect("PureData policy rejects all non-data variants");
    Ok(Document::new(
        header,
        pure_body,
        tomet_span::Span::new(0, src.len()),
    ))
}

/// Lowers a CST root from `parse_cst_data_file` into a pure cotomet [`Document<cotomet::Member>`],
/// accepting optional leading `::attribute` headers followed by keyed entries/scopes or a lone value.
pub fn lower_cotomet_document_or_value(
    root: &SyntaxNode,
    src: &str,
) -> Result<Document<cotomet::Member>> {
    crate::lower::reject_too_deep(root).map_err(|e| e.located_in(src))?;
    let (header, body) = crate::element::lower_root_member(
        root,
        DataPolicy::PureData {
            in_attribute: false,
        },
    )
    .map_err(|e| e.located_in(src))?;
    let pure_body =
        cotomet::Member::try_from(body).expect("PureData policy rejects all non-data variants");
    Ok(Document::new(
        header,
        pure_body,
        tomet_span::Span::new(0, src.len()),
    ))
}

pub(crate) fn err(pos: usize, message: impl Into<String>) -> Error {
    Error {
        message: message.into(),
        line: 0,
        column: 0,
        offset: pos,
    }
}
