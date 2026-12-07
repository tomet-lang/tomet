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

pub fn document_to_tmt_with_config(doc: &Document, config: &PrinterConfig) -> String {
    let mut out = String::new();
    block::render_file(doc, config, &mut out);
    out
}
