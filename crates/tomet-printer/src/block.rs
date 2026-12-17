//! Rendering blocks, sections, headings, and lists.

use tomet_ast::{Block, Element, Inline, List, Placement, Section};
use tomet_config::PrinterConfig;
use tomet_semantics::{ElementKind, classify_std_lenient, heading_level};
use tomet_style::{BracketSpacing, ContentLayout, ParagraphSeparator, stands_like_a_paragraph};

use crate::element::{
    render_connects, render_declaration, render_element, render_element_value, render_hole,
    render_interp, render_type_seat,
};
use crate::id::render_id;
use crate::inline::{render_content_blocks, render_inlines};
use crate::value::render_args;

pub(crate) fn render_file(file: &tomet_ast::Document, config: &PrinterConfig, out: &mut String) {
    let blank_between = config.format.attribute_blank_between.unwrap_or(true);
    for (i, decl) in file.header.iter().enumerate() {
        if i > 0 && blank_between {
            out.push('\n');
        }
        out.push_str(&render_declaration(decl, config));
        out.push('\n');
    }
    let mut body_out = String::new();
    if let Some(first_block) = render_blocks(&file.body, config, &mut body_out) {
        if !file.header.is_empty() {
            let want_blank = match first_block {
                Block::Section(_) => config
                    .format
                    .section_blank_before
                    .or(config.format.attribute_blank_after)
                    .unwrap_or(true),
                _ => config.format.attribute_blank_after.unwrap_or(true),
            };
            if want_blank {
                out.push('\n');
            }
        }
        out.push_str(&body_out);
    }
    let trimmed_len = out.trim_end_matches('\n').len();
    if trimmed_len == 0 {
        out.clear();
    } else {
        out.truncate(trimmed_len);
        out.push('\n');
    }
}

/// Renders a run of sibling blocks -- a document's, a section's, an element's `[content]` -- with a
/// blank line between each one that writes something, returning the first rendered block (if any).
/// Without one, two paragraphs read back as one, and an element that starts the next line joins the
/// paragraph before it.
///
/// With `paragraph.separator: semicolon` a `;` opening the next block's line stands in for the
/// blank line, but only between two blocks that [`flows`]; a heading, a list or a code block
/// keeps its blank line.
///
/// Blank lines before a `Block::Section` follow `section.blank_before` (default `true`), or
/// `section.blank_before.or(section.blank_after).unwrap_or(true)` when the immediately preceding
/// block was an empty section (heading with no renderable child blocks).
pub(crate) fn render_blocks<'a>(
    blocks: &'a [Block],
    config: &PrinterConfig,
    out: &mut String,
) -> Option<&'a Block> {
    let semicolon = config.format.paragraph_separator == Some(ParagraphSeparator::Semicolon);
    let mut first_rendered: Option<&'a Block> = None;
    let mut previous: Option<(&'a Block, bool)> = None;
    for block in blocks {
        let mut text = String::new();
        let is_empty_section = match block {
            Block::Section(sec) => !render_section(sec, config, &mut text),
            _ => {
                render_block(block, config, &mut text);
                false
            }
        };
        // A block that writes nothing (an empty paragraph) is not there: it gets no separator.
        if text.is_empty() {
            continue;
        }
        if first_rendered.is_none() {
            first_rendered = Some(block);
        }
        if let Some((prev_block, prev_is_empty_section)) = previous {
            if matches!(block, Block::Section(_)) {
                let want_blank = if prev_is_empty_section {
                    config
                        .format
                        .section_blank_before
                        .or(config.format.section_blank_after)
                        .unwrap_or(true)
                } else {
                    config.format.section_blank_before.unwrap_or(true)
                };
                if want_blank {
                    out.push('\n');
                }
            } else {
                let separator = if semicolon && flows(prev_block, config) && flows(block, config) {
                    ParagraphSeparator::Semicolon
                } else {
                    ParagraphSeparator::Blank
                };
                out.push_str(&separator.after_line_end(""));
            }
        }
        out.push_str(&text);
        previous = Some((block, is_empty_section));
    }
    first_rendered
}

/// Is `block` one that a `;` can set off from a neighbour like a blank line does? One that
/// [`stands_like_a_paragraph`], bar the printer's own exceptions: a heading, which prints as `=[ ]`
/// sugar that `;` would not precede, and a paragraph that prints nothing.
#[deny(clippy::wildcard_enum_match_arm)]
fn flows(block: &Block, config: &PrinterConfig) -> bool {
    stands_like_a_paragraph(block)
        && match block {
            Block::Paragraph(p) => {
                !matches!(
                    p.content.first(),
                    Some(Inline::Element(el)) if classify_std_lenient(el.as_view()) == ElementKind::Heading
                ) && !render_inlines(&p.content, config).trim().is_empty()
            }
            Block::Element(el) => classify_std_lenient(el.as_view()) != ElementKind::Heading,
            // No exception of their own; a section and a list are already out.
            Block::Hole(_)
            | Block::Expr(_)
            | Block::TypeSlot(_)
            | Block::Section(_)
            | Block::List(_) => true,
        }
}

#[deny(clippy::wildcard_enum_match_arm)]
pub(crate) fn render_block(block: &Block, config: &PrinterConfig, out: &mut String) {
    match block {
        // A heading element that opens a paragraph (it shares the paragraph
        // with other text, so it is `Placement::Inline`) --
        // rare, and flagged by `tomet-semantics::shape_mismatch` as a
        // kind that cannot actually be inline, but still round-trips.
        // It still sits at the document's own top level, at a genuine
        // line start, not buried inside another element's content the
        // way `nested_inline_heading_does_not_reserialize_as_hash_sugar`
        // guards against. So its sugar is still valid to print here: only
        // the placement, not the sugar, has changed. `render_inlines`
        // (shared with truly-nested content) has no heading arm and
        // would otherwise fall back to the full `@heading(...)` form for
        // exactly this case.
        //
        // A list cannot join a paragraph this way: `List` is a
        // first-class `Block` variant, with no `Inline` form at all
        // (see `tomet_ast::List`'s own doc comment), so it can never sit
        // as `p.content.first()` in the first place -- a list is always
        // block-level, by construction, the same way a `Section` is.
        Block::Paragraph(p)
            if matches!(
                p.content.first(),
                Some(Inline::Element(el)) if el.placement == Placement::Inline
                    && classify_std_lenient(el.as_view()) == ElementKind::Heading
            ) =>
        {
            let Some(Inline::Element(first)) = p.content.first() else {
                unreachable!()
            };
            let mut head = String::new();
            render_heading_element(first, config, &mut head);
            out.push_str(head.trim_end_matches('\n'));
            out.push_str(&render_inlines(&p.content[1..], config));
            out.push('\n');
        }
        Block::Paragraph(p) => {
            let inlines_text = render_inlines(&p.content, config);
            if !inlines_text.trim().is_empty() {
                out.push_str(&inlines_text);
                out.push('\n');
            }
        }
        Block::Element(el) if classify_std_lenient(el.as_view()) == ElementKind::Heading => {
            render_heading_element(el, config, out)
        }
        Block::Element(el) => {
            out.push_str(&render_element(el.as_view(), config));
            out.push('\n');
        }
        Block::Hole(hole) => {
            out.push_str(&render_hole(hole, config));
            out.push('\n');
        }
        Block::Section(sec) => {
            render_section(sec, config, out);
        }
        Block::List(list) => render_list(list, config, out),
        Block::Expr(interp) => {
            out.push_str(&render_interp(interp));
            out.push('\n');
        }
        Block::TypeSlot(seat) => {
            out.push_str(&render_type_seat(seat));
            out.push('\n');
        }
    }
}

/// The spaces inside a section's brackets: none unless asked for.
fn section_spacing(config: &PrinterConfig) -> BracketSpacing {
    config
        .format
        .section_brackets
        .unwrap_or(BracketSpacing::Tight)
}

/// Renders a section heading and its child blocks, returning `true` if the section had at least
/// one renderable child block.
pub(crate) fn render_section(sec: &Section, config: &PrinterConfig, out: &mut String) -> bool {
    let level = sec.level.max(1);
    out.push_str(&"=".repeat(level));
    let is_bare = config.format.section_title == Some(tomet_style::SectionTitleStyle::Bare);
    if !sec.title.is_empty() {
        if is_bare {
            out.push(' ');
            out.push_str(&render_inlines(&sec.title, config));
        } else {
            out.push_str(&section_spacing(config).wrap(&render_inlines(&sec.title, config)));
        }
    }
    if let Some(args) = &sec.data.args {
        if is_bare && !sec.title.is_empty() {
            out.push(' ');
        }
        out.push('(');
        out.push_str(&render_args(args, None, config));
        out.push(')');
    }
    if let Some(value) = &sec.data.meta {
        out.push(' ');
        out.push_str(&render_element_value(value, config));
    }
    if sec.id.is_some() {
        out.push(' ');
    }
    out.push_str(&render_id(sec.id.as_ref()));
    out.push_str(&render_connects(&sec.connects, config));
    out.push('\n');

    let mut child_out = String::new();
    if let Some(first_child) = render_blocks(&sec.blocks, config, &mut child_out) {
        let want_blank = match first_child {
            Block::Section(_) => config
                .format
                .section_blank_before
                .or(config.format.section_blank_after)
                .unwrap_or(true),
            _ => config.format.section_blank_after.unwrap_or(false),
        };
        if want_blank {
            out.push('\n');
        }
        out.push_str(&child_out);
        true
    } else {
        false
    }
}

/// Called only from `render_block`'s two top-level dispatch arms (a
/// standalone `Block::Element`, or the first item of a `Block::Paragraph`
/// it joined by the default placement rule), never from the shared,
/// recursively-called `render_element` (which `render_inlines`/
/// `Group::Children` both call for genuinely nested/inline
/// elements) -- a nested `@heading(...)` must not round-trip back to
/// `#`-sugar,
/// consistent with `tomet-html`/`tomet-markdown`'s
/// equivalent gating for the same resolved decision.
pub(crate) fn render_heading_element(el: &Element, config: &PrinterConfig, out: &mut String) {
    let level = heading_level(el.as_view()).unwrap_or(1) as usize;
    let content = el.content.as_deref().unwrap_or(&[]);
    out.push_str(&"#".repeat(level));
    out.push_str(&section_spacing(config).wrap(&render_content_blocks(content, config)));
    if let Some(value) = &el.data.meta {
        out.push(' ');
        out.push_str(&render_element_value(value, config));
    }
    if el.id.is_some() {
        out.push(' ');
    }
    out.push_str(&render_id(el.id.as_ref()));
    out.push_str(&render_connects(&el.connects, config));
    out.push('\n');
}

pub(crate) fn render_list(list: &List, config: &PrinterConfig, out: &mut String) {
    render_list_with_indent(list, 0, config, out);
}

pub(crate) fn render_list_with_indent(
    list: &List,
    indent: usize,
    config: &PrinterConfig,
    out: &mut String,
) {
    let ordered = list.ordered;
    let indent_str = "  ".repeat(indent);
    for item in &list.items {
        // The combine notation (`-@name(...)`): the item is a real, named
        // `Element` identical to what a standalone `@name(...)` would
        // parse to, so it round-trips through the exact same
        // `render_element` a standalone one would use -- no marker, no
        // `( )`-wrapping, just the bare `-`/`-.` prefix directly against
        // `@name`.
        if let Some(element) = item.as_element_view() {
            out.push_str(&indent_str);
            out.push_str(if ordered { "-." } else { "-" });
            out.push_str(&render_element(element, config));
            out.push('\n');
            if let Some(sub) = &item.sublist {
                render_list_with_indent(sub, indent + 1, config, out);
            }
            continue;
        }

        let prefix = if ordered {
            "-. ".to_string()
        } else {
            "- ".to_string()
        };
        let mut head_prefix = String::new();
        head_prefix.push_str(&indent_str);
        head_prefix.push_str(&prefix);
        if let Some(marker) = &item.data.args {
            head_prefix.push('(');
            head_prefix.push_str(&render_args(marker, None, config));
            head_prefix.push_str(") ");
        }

        // The content of an item stands on the item's own line(s): a block it ends with (an
        // element placed as a block) does not bring a line end of its own.
        let content_str = render_content_blocks(&item.content, config);
        let content_str = content_str.trim_end_matches('\n');
        let lines: Vec<&str> = content_str.lines().collect();
        let item_attrs = item.data.meta.as_ref();

        if lines.len() > 1
            && config.format.list_multiline_style_content == Some(ContentLayout::Pipe)
        {
            // What follows the content in brackets comes before a run, on the item's line, and
            // the run's later markers stand under its first.
            let mut line = head_prefix.clone();
            if let Some(attrs) = item_attrs {
                line.push_str(&render_element_value(attrs, config));
            }
            line.push_str(&render_id(item.id.as_ref()));
            line.push_str(&render_connects(&item.connects, config));
            let column = line.chars().count();
            out.push_str(&line);
            out.push_str(&tomet_style::pipe_run(&lines, &" ".repeat(column)));
            out.push('\n');
        } else if lines.len() > 1
            && let Some(layout) = config.format.list_multiline_style_content
        {
            // The content stands two columns under the marker, and so does the closing bracket.
            let pad = " ".repeat(head_prefix.chars().count() + 2);
            out.push_str(&head_prefix);
            out.push_str(&layout.render_item(&lines, &pad));
            if let Some(attrs) = item_attrs {
                out.push(' ');
                out.push_str(&render_element_value(attrs, config));
            }
            if item.id.is_some() {
                out.push(' ');
            }
            out.push_str(&render_id(item.id.as_ref()));
            out.push_str(&render_connects(&item.connects, config));
            out.push('\n');
        } else {
            out.push_str(&head_prefix);
            out.push_str(content_str);
            if let Some(attrs) = item_attrs {
                out.push(' ');
                out.push_str(&render_element_value(attrs, config));
            }
            if item.id.is_some() {
                out.push(' ');
            }
            out.push_str(&render_id(item.id.as_ref()));
            out.push_str(&render_connects(&item.connects, config));
            out.push('\n');
        }
        if let Some(sub) = &item.sublist {
            render_list_with_indent(sub, indent + 1, config, out);
        }
    }
}
