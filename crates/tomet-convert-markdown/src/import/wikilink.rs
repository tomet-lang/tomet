//! Post-import pass over inline text: detects `[[wiki]]`/`![[embed]]`
//! links and bare `http(s)://`/`mailto:` URLs (pulldown-cmark doesn't
//! parse either as its own event).

use tomet_ast::{Block, Element, File, Inline, List, Name, Text, Tuple, Value};
use tomet_scalar::Scalar;
use tomet_span::Span;
use tomet_tree::element_new;

pub(super) fn post_process_document_wikilinks(doc: &mut File) {
    for block in &mut doc.body {
        post_process_block_wikilinks(block);
    }
}

#[deny(clippy::wildcard_enum_match_arm)]
fn post_process_block_wikilinks(block: &mut Block) {
    match block {
        Block::Paragraph(p) => {
            p.content = post_process_inlines_wikilinks(std::mem::take(&mut p.content));
        }
        Block::Element(el) => {
            post_process_element_wikilinks(el);
        }
        Block::Section(sec) => {
            sec.title = post_process_inlines_wikilinks(std::mem::take(&mut sec.title));
            for child in &mut sec.blocks {
                post_process_block_wikilinks(child);
            }
        }
        Block::List(list) => post_process_list_wikilinks(list),
        Block::Interp(_) | Block::Hole(_) | Block::TypeSeat(_) => {}
    }
}

fn post_process_list_wikilinks(list: &mut List) {
    for item in &mut list.items {
        for block in item.content.iter_mut() {
            post_process_block_wikilinks(block);
        }
        if let Some(sub) = &mut item.sublist {
            post_process_list_wikilinks(sub);
        }
    }
}

fn post_process_element_wikilinks(el: &mut Element) {
    if el.name.is_bare_named("raw") {
        return;
    }
    if let Some(content) = &mut el.content {
        for block in content.iter_mut() {
            post_process_block_wikilinks(block);
        }
    }
}

#[deny(clippy::wildcard_enum_match_arm)]
fn post_process_inlines_wikilinks(inlines: Vec<Inline>) -> Vec<Inline> {
    let mut new_inlines = Vec::new();
    for inline in inlines {
        match inline {
            Inline::Text(t) => {
                new_inlines.extend(parse_urls_and_wikilinks(&t.value));
            }
            Inline::Element(mut el) => {
                post_process_element_wikilinks(&mut el);
                new_inlines.push(Inline::Element(el));
            }
            // Not text to scan for URLs/wikilinks: a break carries no
            // characters, and raw content (code block bodies -- already
            // skipped a level up by the `raw` check above) must stay
            // verbatim.
            other @ (Inline::SoftBreak(_)
            | Inline::LineBreak(_)
            | Inline::Raw(_)
            | Inline::Interp(_)
            | Inline::TypeSeat(_)) => {
                new_inlines.push(other);
            }
            Inline::Hole(_) => {}
        }
    }
    new_inlines
}

fn find_next_url(text: &str) -> Option<(usize, usize)> {
    let mut search_from = 0;
    while search_from < text.len() {
        let rest = &text[search_from..];
        let rel_http = rest.find("http://");
        let rel_https = rest.find("https://");
        let rel_mailto = rest.find("mailto:");

        let first_rel = match (rel_http, rel_https, rel_mailto) {
            (None, None, None) => return None,
            (a, b, c) => [a, b, c].into_iter().flatten().min().unwrap(),
        };

        let idx = search_from + first_rel;

        if idx > 0 {
            let prev_char = text[..idx].chars().next_back().unwrap();
            if prev_char.is_alphanumeric() {
                search_from = idx + 1;
                continue;
            }
        }

        let url_sub = &text[idx..];
        let end_rel = url_sub
            .find(|c: char| c.is_whitespace() || c < ' ')
            .unwrap_or(url_sub.len());

        let url_end = idx + end_rel;
        return Some((idx, url_end));
    }
    None
}

fn parse_urls_and_wikilinks(text: &str) -> Vec<Inline> {
    let mut result = Vec::new();
    let mut remaining = text;

    while !remaining.is_empty() {
        let url_match = find_next_url(remaining);
        let wiki_start = remaining.find("[[");

        match (url_match, wiki_start) {
            (Some((u_start, u_end)), None) => {
                if u_start > 0 {
                    let seg = &remaining[..u_start];
                    if !seg.is_empty() {
                        result.push(Inline::Text(Text::new(seg.to_string(), Span::dummy())));
                    }
                }
                let url_str = &remaining[u_start..u_end];
                let mut el = element_new(Name::bare("link"));
                el.data.args = Some(Tuple::from_named([(
                    "target".to_string(),
                    Value::Scalar(Scalar::Text(url_str.to_string())),
                )]));
                result.push(Inline::Element(el));
                remaining = &remaining[u_end..];
            }
            (None, Some(start_idx)) => {
                parse_one_wikilink(&mut result, &mut remaining, start_idx);
            }
            (Some((u_start, u_end)), Some(start_idx)) => {
                if u_start < start_idx {
                    if u_start > 0 {
                        let seg = &remaining[..u_start];
                        if !seg.is_empty() {
                            result.push(Inline::Text(Text::new(seg.to_string(), Span::dummy())));
                        }
                    }
                    let url_str = &remaining[u_start..u_end];
                    let mut el = element_new(Name::bare("link"));
                    el.data.args = Some(Tuple::from_named([(
                        "target".to_string(),
                        Value::Scalar(Scalar::Text(url_str.to_string())),
                    )]));
                    result.push(Inline::Element(el));
                    remaining = &remaining[u_end..];
                } else {
                    parse_one_wikilink(&mut result, &mut remaining, start_idx);
                }
            }
            (None, None) => {
                if !remaining.is_empty() {
                    result.push(Inline::Text(Text::new(
                        remaining.to_string(),
                        Span::dummy(),
                    )));
                }
                break;
            }
        }
    }

    result
}

fn parse_one_wikilink(result: &mut Vec<Inline>, remaining: &mut &str, start_idx: usize) {
    if let Some(end_idx) = remaining[start_idx + 2..].find("]]") {
        let actual_end_idx = start_idx + 2 + end_idx;

        let is_embed = start_idx > 0 && remaining.as_bytes()[start_idx - 1] == b'!';
        let text_end_idx = if is_embed { start_idx - 1 } else { start_idx };

        if text_end_idx > 0 {
            let segment = &remaining[..text_end_idx];
            if !segment.is_empty() {
                result.push(Inline::Text(Text::new(
                    segment.to_string(),
                    Span::dummy(),
                )));
            }
        }

        // `![[embed]]` (image-style) keeps the plain name as `target` --
        // `<embed>` never strips a scheme prefix at render time, it just
        // uses `target` as-is for `src`/etc. `[[wiki]]` (regular) is a real
        // `@link`, so it needs the `ref:` scheme prefix embedded in the
        // string for `target_scheme` (downstream) to recognize it as a
        // wikilink-style, search-by-name reference rather than a plain
        // relative file path.
        let sigil = if is_embed {
            Name::bare("embed")
        } else {
            Name::bare("link")
        };
        let target_key_value = |raw: &str| -> String {
            if is_embed {
                raw.to_string()
            } else {
                format!("ref:{raw}")
            }
        };

        let inner = &remaining[start_idx + 2..actual_end_idx];
        let unescaped_inner = inner.replace(r"\|", "|");
        let wikilink_el = if let Some((target, display)) = unescaped_inner.split_once('|') {
            let target = target.trim();
            let display = display.trim();
            let mut el = element_new(sigil);
            el.data.args = Some(Tuple::from_named([(
                "target".to_string(),
                Value::Scalar(Scalar::Text(target_key_value(target))),
            )]));
            el.content = Some(vec![Block::Paragraph(tomet_ast::Paragraph::new(
                vec![Inline::Text(Text::new(
                    display.to_string(),
                    Span::dummy(),
                ))],
                Span::dummy(),
            ))]);
            el
        } else {
            let target = unescaped_inner.trim();
            let mut el = element_new(sigil);
            el.data.args = Some(Tuple::from_named([(
                "target".to_string(),
                Value::Scalar(Scalar::Text(target_key_value(target))),
            )]));
            el
        };

        result.push(Inline::Element(wikilink_el));
        *remaining = &remaining[actual_end_idx + 2..];
    } else {
        let segment = &remaining[..start_idx + 2];
        if !segment.is_empty() {
            result.push(Inline::Text(Text::new(
                segment.to_string(),
                Span::dummy(),
            )));
        }
        *remaining = &remaining[start_idx + 2..];
    }
}
