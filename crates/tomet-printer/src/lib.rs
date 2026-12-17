//! Serializes a `tomet_ast::Document` back to `.tmt` source text
//! (no span info required, unlike `tomet-formatter`, which
//! re-formats existing `.tmt` text losslessly using spans -- this crate
//! is for documents that never had `.tmt` source to begin with, e.g.
//! ones built from Markdown or edited purely at the AST level). Uses
//! `tomet_config::PrinterConfig` (see that crate for config
//! loading/discovery) to drive formatting choices: meta format
//! (yaml/json/toml), link-key spacing, callout/list style, and code block line markers.

pub mod block;
pub mod element;
pub mod id;
pub mod inline;
mod value;

#[cfg(test)]
mod tests;

pub use element::render_element;

use tomet_ast::Document;
use tomet_config::PrinterConfig;

/// Serialize a [`Document`] AST into Tomet (`.tmt`) source string using document-level config or defaults.
pub fn document_to_tmt(doc: &Document) -> String {
    let config = PrinterConfig::from_doc(doc);
    document_to_tmt_with_config(doc, &config)
}

/// A [`tomet_ast::Hole`] as the box it was written as, `<?matcher(args){value}>[content]`,
/// with the document-independent default configuration.
///
/// For a reader that has no rendering of a hole and shows it as it was written, the way an
/// interpolation nobody evaluated is shown (`tomet-convert-*`).
pub fn hole_to_tm(hole: &tomet_ast::Hole) -> String {
    element::render_hole(hole, &PrinterConfig::default())
}

/// The Tomet text of `content` as it stands between its brackets, without them: its blocks one
/// after another, the lines of one paragraph on lines of their own and paragraphs parted by an
/// empty line. Laid out as `[...]` by a `tomet_style::ContentLayout` or as a `|` run by
/// `tomet_style::pipe_run`, it reads back as the same blocks.
pub fn content_to_tmt(content: &[tomet_ast::Block], config: &PrinterConfig) -> String {
    inline::render_content_blocks(content, config)
        .trim_end_matches('\n')
        .to_string()
}

/// A [`tomet_ast::Value`] as `.tmt` text, the way it is written in a value slot: for a writer of
/// data that holds Tomet (cotomet's elements and content).
pub fn value_to_tmt(value: &tomet_ast::Value, config: &PrinterConfig) -> String {
    value::render_value_inner_with_config(value, config)
}

/// What follows the `(args)` of an element standing in a value slot -- its `[content]`, `{...}`
/// group, `#(id)` and connects -- as [`value_to_tmt`] writes them: for a writer that lays the
/// `(args)` out itself (cotomet's `tuple.expand_calls`).
pub fn element_tail_to_tmt(el: &tomet_ast::Element, config: &PrinterConfig) -> String {
    value::render_element_tail(el, config)
}

pub fn document_to_tmt_with_config(doc: &Document, config: &PrinterConfig) -> String {
    let mut out = String::new();
    block::render_file(doc, config, &mut out);
    out
}
