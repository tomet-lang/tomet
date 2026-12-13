//! Whitespace-hygiene and layout formatter for `.tmt` source text.
//!
//! [`format_source`] is AST-aware using source `Span`
//! metadata. Normalizes whitespace policy (LF line endings, no trailing
//! whitespace, collapsed excess blank lines, exactly one final newline)
//! while losslessly preserving literal whitespace and blank lines inside
//! raw/verbatim content (a ``` fenced code block, nested in `[content]`
//! or at the document's own top level). It never changes the parsed
//! `File` -- the `does_not_change_the_parsed_document` test in the
//! `tomet-tests` package asserts this across the whole shared corpus, and
//! its `KNOWN_FORMAT_CHANGES_DOCUMENT` exception list is empty.
//!
//! The list is empty because a raw body is a backtick fence, which is
//! delimited by a *line*: no character inside the body can end it early
//! or make the formatter disagree with the parser about where verbatim
//! content begins. Were a raw body delimited by matched brackets, a
//! source that wrote full-width `｛｝` where the grammar wants ASCII `{}`
//! would not opt into raw at all, leave no raw span to protect, and have
//! the trailing-whitespace rule run over content meant to be verbatim.
//! The bug class is excluded by construction rather than by exception.
//!
//! [`format_source_with_config`] formats tables according to `PrinterConfig`
//! (e.g. `element.table.adjust_width`, `element.table.max_col_width`, `element.table.align`), sets paragraphs
//! off by a blank line or a `;` (`paragraph.separator`, [`format_paragraph_separators`]),
//! aligns the values of multi-line `(...)`, `{...}`, and `name { ... }` groups (`tuple.align_values`,
//! [`format_map_alignment`]), formats optional commas in multi-line `(...)`, `{...}`, and
//! `name { ... }` groups (`tuple.multiline_comma`, [`format_multiline_commas`]), collapses consecutive standalone closing
//! `)` lines of nested `(...)` groups (`tuple.collapse_closing_parens`, [`format_closing_parens`]),
//! lays out the content of a
//! callout or a list item that runs over several
//! lines (`element.callout.style.content`, `list.multiline.style.content`, [`format_content_layouts`]), formats
//! section titles and bracket spacing (`section.title`, `section.space_inside_brackets`, [`format_section_titles`],
//! [`format_section_brackets`]), spaces the colon of a link's `target` (`element.link.no_space`, [`format_link_targets`]),
//! spaces blank lines around sections (`section.blank_before`, `section.blank_after`, [`format_section_blank_lines`]) and
//! preamble declarations (`attribute.blank_between`, `attribute.blank_after`, [`format_attribute_blank_lines`]),
//! formats fenced code block body lines (`code.fence.lines`, [`format_fence_lines`]),
//! lays the fields of a `::meta` out (`meta.always_newline`, [`format_meta_layout`]) and applies
//! [`format_source`]. It never changes what document metadata (`::meta`) says -- a field's type, format
//! or prefix is the printer's business, not its -- and injects no structural elements.
//!
//! For standalone cotomet files (`.ctmt`), [`format_data_source`] performs whitespace hygiene
//! while [`format_data_source_with_config`] also applies `::meta` layout, multi-line comma
//! formatting, and value alignment across root entries, tuples, and scopes.

pub mod align;
pub mod attribute;
pub mod clean;
pub mod comma;
pub mod data;
mod edit;
pub mod fence;
pub mod heading;
pub mod layout;
pub mod meta;
pub mod paragraph;
pub mod parens;
pub mod reorder;
pub mod section;
pub mod spacing;
pub mod table;
pub mod tuple;

#[cfg(test)]
mod tests;

pub use align::{format_data_map_alignment, format_map_alignment};
pub use attribute::format_attribute_blank_lines;
pub use clean::clean_whitespace;
pub use comma::{format_data_multiline_commas, format_multiline_commas};
pub use data::{format_data_source, format_data_source_with_config};
pub use fence::format_fence_lines;
pub use heading::format_heading_blank_lines;
pub use layout::format_content_layouts;
pub use meta::{format_data_meta_layout, format_meta_layout};
pub use paragraph::format_paragraph_separators;
pub use parens::format_closing_parens;
pub use reorder::format_element_group_order;
pub use section::{format_section_blank_lines, format_section_brackets, format_section_titles};
pub use spacing::{format_heading_brackets, format_link_targets};
pub use table::format_tables_with_config;
pub use tuple::format_data_tuple_layout;

use tomet_config::PrinterConfig;

/// Format `src` in place (returns a new `String`). Idempotent:
/// `format_source(&format_source(src)) == format_source(src)`.
pub fn format_source(src: &str) -> String {
    let normalized = src.replace("\r\n", "\n").replace('\r', "\n");
    clean::clean_whitespace(&normalized)
}

/// Formats `src` by applying configured table layout formatting, element group order, paragraph
/// separators, value alignment, and whitespace hygiene.
/// Never changes what metadata says, only where its fields break and how they are aligned, and inserts no structural blocks.
pub fn format_source_with_config(src: &str, config: &PrinterConfig) -> String {
    let formatted_tables = table::format_tables_with_config(src, config);
    let formatted_elements =
        if config.format.group_order.is_some() || config.format.link_group_order.is_some() {
            reorder::format_element_group_order(&formatted_tables, config)
        } else {
            formatted_tables
        };
    let laid_out = layout::format_content_layouts(&formatted_elements, config);
    let fenced = fence::format_fence_lines(&laid_out, config);
    let metad = meta::format_meta_layout(&fenced, config);
    let commad = comma::format_multiline_commas(&metad, config);
    let separated = paragraph::format_paragraph_separators(&commad, config);
    let aligned = align::format_map_alignment(&separated, config);
    let collapsed = parens::format_closing_parens(&aligned, config);
    let titled = section::format_section_titles(&collapsed, config);
    let headed = section::format_section_brackets(&titled, config);
    let linked = spacing::format_link_targets(&headed, config);
    let decl_blanks = attribute::format_attribute_blank_lines(&linked, config);
    let heading_blanks = section::format_section_blank_lines(&decl_blanks, config);
    format_source(&heading_blanks)
}
