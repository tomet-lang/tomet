//! =[ tomet-html ]
//!
//! HTML renderer for Tomet AST documents.
//!
//! =[ Responsibilities ]
//!
//! - (Full Page & Fragment Rendering)
//!   | [`render_page`] / [`render_page_with`]: Renders a complete standalone HTML document
//!   | with DOCTYPE, CSS styling, and head metadata.
//!   | [`render_body`] / [`render_body_with`]: Renders the HTML fragment representing the body content.
//! - (Advanced Rendering Options)
//!   | Heading numbering (`number_headings: true`), automatic slug anchors (`auto_slug_headings: true`),
//!   | document language setting, and semantic CSS classes for callouts and custom elements.
//! - (Comment Syntax (`comment`))
//!   | `@comment` renders as an HTML comment. The syntax of one (`<!-- ... -->`, and what may not
//!   | appear inside) is [`comment::render`] and [`comment::parse`], which the converters for
//!   | formats that carry raw HTML (CommonMark, Pandoc) use as well, so it is spelled once.
//!
//! This is a generic, data-driven mapping: most `<T>`/`@name` elements become `<div>`/`<span>`
//! tags carrying `args` as `data-*` attributes. Built-in elements like `@link`, `::meta`, and
//! `@links(){}` containers receive dedicated HTML representations.

mod block;
pub mod comment;
pub(crate) mod elements;
mod util;

use std::fmt;
use std::sync::Arc;

use crate::block::render_block;
use crate::elements::{HeadingState, render_footnotes};
use crate::util::{escape_attr, escape_html};
use tomet_ast::{Block, File};
use tomet_semantics::{Bindings, FootnoteRegistry, TupleView};

const DEFAULT_STYLE: &str = "\
body { font-family: sans-serif; line-height: 1.6; max-width: 48rem; margin: 2rem auto; padding: 0 1rem; }
.tmt-element { border-left: 2px solid #ccc; padding-left: 0.5rem; }
.tmt-caution { border-left-color: #d9822b; background: #fff8ee; padding: 0.5rem; }
.tmt-links dt { font-weight: bold; }
.tmt-value { color: #666; font-family: monospace; }
.tmt-hr-titled { display: flex; align-items: center; gap: 0.75rem; margin: 1.5rem 0; }
.tmt-hr-titled hr { flex: 1; margin: 0; }
.tmt-heading-number { color: #888; margin-right: 0.5em; }
";

/// Output shape choices for [`render_page_with`]/[`render_body_with`]. The
/// zero-value (`Default`) is the plain, unnumbered rendering `render_page`/
/// `render_body` produce -- opting into anything here is always an
/// explicit choice, never a behavior change for callers of those two
/// functions.
#[derive(Debug, Clone, Default)]
pub struct RenderOptions {
    /// Number headings by nesting level (`1`, `1.1`, `1.2`, `2`, ...),
    /// restarting a deeper level's counter whenever a shallower one
    /// advances -- the "advanced" output pattern, as opposed to the plain
    /// default.
    pub number_headings: bool,
    /// Give every heading with no explicit `{id:...}` an `id` slugified
    /// from its text (lowercased, runs of whitespace/punctuation collapsed
    /// to `-`), the way Markdown processors generate anchors -- duplicate
    /// slugs within one document get `-2`/`-3`/... suffixes. An explicit
    /// `{id:...}` always wins and is never touched.
    pub auto_slug_headings: bool,
    /// `<html lang="...">` for [`render_page`]/[`render_page_with`]'s page
    /// shell. Ignored by [`render_body`]/[`render_body_with`], which never
    /// emit an `<html>` tag at all. `None` writes no `lang` attribute: a
    /// language nobody stated is not guessed. `Some(lang)` writes it
    /// (e.g. `Some("en".to_string())`).
    pub lang: Option<String>,
    /// A hook for element kinds this crate assigns no built-in meaning to
    /// -- `ElementKind::Custom`, most often a namespaced embedded-vocabulary
    /// element like `doc.icon`, which `tomet_semantics` resolves but
    /// deliberately never draws (see
    /// `tomet_semantics::builtin_doc_vocabularies`). `None` keeps every
    /// existing caller's output unchanged (the generic `<span>`/`<div>`
    /// fallback); a hook that returns `None` for a given element falls
    /// back to that same rendering, so it only needs to answer for the
    /// kinds it actually knows.
    pub custom_element: Option<CustomElementRenderer>,
    /// Tag every editable leaf block -- a paragraph, a heading, a list
    /// item, or any other top-level block (table, quote, hr, ...) -- with
    /// `data-tmt-start`/`data-tmt-end` holding that node's `Span` byte
    /// offsets in the source document. `false` keeps every existing
    /// caller's output byte-for-byte unchanged; a consumer that needs to
    /// map a rendered element back to its source range (e.g. an in-page
    /// editor splicing an edit into the `.tmt` file) opts in.
    ///
    /// A list/table is not itself tagged, only its items/rows-as-a-whole
    /// -- see the `render_list`/`render_block` doc comments for what
    /// "leaf" means for each block kind, including the current gap around
    /// table cells (`tomet_semantics::parse_table_rows` does not track
    /// offsets, so `@table` is tagged as a single leaf, not per-cell).
    pub emit_source_spans: bool,
    /// Wrap hierarchical sections in `<section class="tmt-section level-{level}">` tags.
    /// Default is `false` (plain unnested `<hN>` headings).
    pub wrap_sections: bool,
}

/// What a [`RenderOptions::custom_element`] hook sees for one element.
///
/// Every fallback element in the document reaches the hook -- most books
/// have far more `card`/`callout`/custom-vocabulary elements than `doc.*`
/// ones -- so [`CustomElementCtx::normalized_args`] is lazy and behind a
/// method rather than a plain field: a hook is expected to check `kind`
/// and return `None` immediately for anything it does not recognize,
/// and elements it declines should never pay for normalizing args they
/// were never going to use.
pub struct CustomElementCtx<'a> {
    /// The dotted or bare name the element resolved to (`"doc.icon"`, `"my-widget"`, ...), in its
    /// vocabulary's own namespace: under `::use(node-graph, as: ng)`, `@ng.node` is
    /// `"node-graph.node"`.
    pub kind: &'a str,
    /// The element's bracketed `[content]`, as parsed blocks (`Vec<Block>`).
    /// Ordinary
    /// inline usage is still exactly one `Block::Paragraph`; a hook that
    /// only ever handled plain inline content can match that one case and
    /// read `Block::Paragraph(p) => &p.content` for the same `&[Inline]`
    /// as the plain inline content itself.
    pub content: Option<&'a [Block]>,
    /// Whether this element sits inline in running text (`span`) or as a
    /// block (`div`) -- the same distinction `render_generic_element` uses.
    pub inline: bool,
    args_view: Box<dyn Fn() -> Option<TupleView<'a, 'static>> + 'a>,
}

impl<'a> CustomElementCtx<'a> {
    pub fn new(
        kind: &'a str,
        content: Option<&'a [Block]>,
        inline: bool,
        args_view: impl Fn() -> Option<TupleView<'a, 'static>> + 'a,
    ) -> Self {
        Self {
            kind,
            content,
            inline,
            args_view: Box::new(args_view),
        }
    }

    /// `args`, viewed against the bindings the document is rendered with, so a positional
    /// argument -- `doc.icon`'s `name`, or one a vault vocabulary declares -- is reached by
    /// its name.
    pub fn args_view(&self) -> Option<TupleView<'a, 'static>> {
        (self.args_view)()
    }
}

/// A [`RenderOptions::custom_element`] hook. A newtype (not a bare
/// `Box<dyn Fn>` field) because `RenderOptions` derives `Debug`/`Clone`,
/// and trait objects need a hand-written `Debug` and an `Arc` (not `Box`)
/// to be `Clone`.
#[derive(Clone)]
pub struct CustomElementRenderer(Arc<dyn Fn(CustomElementCtx) -> Option<String> + Send + Sync>);

impl CustomElementRenderer {
    pub fn new(f: impl Fn(CustomElementCtx) -> Option<String> + Send + Sync + 'static) -> Self {
        Self(Arc::new(f))
    }
}

impl fmt::Debug for CustomElementRenderer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("CustomElementRenderer(..)")
    }
}

/// Render a full standalone HTML document with the plain (unnumbered)
/// heading style. See [`render_page_with`] for the numbered variant.
///
/// `bindings` are the names `doc` has in scope (`Bindings` in `tomet-semantics`): what an element
/// name means is what it resolves to there, so an aliased `@ng.node` renders as the
/// `node-graph.node` it is. Whoever loaded the document knows its vocabularies and builds them
/// (a vault's `bindings`); a caller with no vault binds the vocabularies tomet carries
/// (`LoadedVocabularies::default().bindings_for(doc)`). This crate never builds its own.
pub fn render_page(doc: &File, bindings: &Bindings, title: &str) -> String {
    render_page_with(doc, bindings, title, &RenderOptions::default())
}

/// Render a full standalone HTML document, applying `options` (e.g.
/// `RenderOptions { number_headings: true }` for the "advanced",
/// sequentially-numbered heading style). `bindings` as in [`render_page`].
pub fn render_page_with(
    doc: &File,
    bindings: &Bindings,
    title: &str,
    options: &RenderOptions,
) -> String {
    let lang = options
        .lang
        .as_deref()
        .map(|lang| format!(" lang=\"{}\"", escape_attr(lang)))
        .unwrap_or_default();
    format!(
        "<!DOCTYPE html>\n<html{lang}>\n<head>\n<meta charset=\"utf-8\">\n<title>{title}</title>\n<style>{style}</style>\n</head>\n<body>\n{body}</body>\n</html>\n",
        title = escape_html(title),
        style = DEFAULT_STYLE,
        body = render_body_with(doc, bindings, options),
    )
}

/// One heading of the rendered body, as it was actually emitted.
///
/// Reported by [`render_body_with_outline`] so a caller building a table of
/// contents reads the renderer's own decisions -- the id it settled on, the
/// number it assigned -- instead of scraping them back out of the HTML.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HeadingInfo {
    /// Nesting level, 1-6, matching the `<h1>`..`<h6>` that was emitted.
    pub level: u8,
    /// The `id` attribute the heading carries, whether written explicitly as
    /// `{id:...}` or generated by `RenderOptions::auto_slug_headings`. `None`
    /// when the heading has no id and so cannot be linked to.
    pub id: Option<String>,
    /// Heading text with inline markup flattened away. Never includes the
    /// number label, which lives in `number`.
    pub text: String,
    /// The dotted label (`"1.2"`) given by `RenderOptions::number_headings`,
    /// or `None` when numbering is off.
    pub number: Option<String>,
}

/// Render just the body content, without the surrounding `<html>` shell,
/// with the plain (unnumbered) heading style. `bindings` as in [`render_page`].
pub fn render_body(doc: &File, bindings: &Bindings) -> String {
    render_body_with(doc, bindings, &RenderOptions::default())
}

/// Render just the body content, applying `options`. `bindings` as in [`render_page`].
pub fn render_body_with(doc: &File, bindings: &Bindings, options: &RenderOptions) -> String {
    render_body_with_outline(doc, bindings, options).0
}

/// Render the body and report its headings, in a single pass.
///
/// The HTML is byte-for-byte what [`render_body_with`] produces; the outline
/// lists every heading the renderer emitted, in document order. `bindings` as in
/// [`render_page`].
pub fn render_body_with_outline(
    doc: &File,
    bindings: &Bindings,
    options: &RenderOptions,
) -> (String, Vec<HeadingInfo>) {
    let mut out = String::new();
    let mut state = HeadingState::default();
    let footnotes = FootnoteRegistry::from_file(doc);
    let cx = RenderCtx {
        options,
        bindings,
        footnotes: &footnotes,
    };
    for block in &doc.body {
        render_block(&cx, block, &mut out, &mut state);
    }
    render_footnotes(&cx, &mut out);
    (out, state.outline)
}

struct RenderCtx<'a> {
    options: &'a RenderOptions,
    bindings: &'a Bindings,
    footnotes: &'a FootnoteRegistry,
}

#[cfg(test)]
mod tests;
