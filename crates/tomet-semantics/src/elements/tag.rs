//! Extracts tags from an element (`@tag(...)`, `@tag[...]`).

use tomet_ast::{Block, ElementView, Inline, List, Tuple, Value};
use tomet_tree::ValueExt;

/// Extracts a list of tag names from a tag element.
/// Inspects `args` (as tuple) and `content` (as plain text).
pub fn extract_tags(el: ElementView<'_>) -> Vec<String> {
    let mut tags = Vec::new();
    if let Some(args) = el.args() {
        extract_tags_from_tuple(args, &mut tags);
    }
    if tags.is_empty()
        && let Some(content) = el.content
    {
        let s = blocks_to_plain(content);
        if !s.trim().is_empty() {
            tags.push(s.trim().to_string());
        }
    }
    tags
}

fn extract_tags_from_tuple(tuple: &Tuple, tags: &mut Vec<String>) {
    for v in tuple.items() {
        extract_tags_from_value(v, tags);
    }
    for (_, member) in tuple.bindings().entries() {
        if let Some(v) = member.as_value() {
            extract_tags_from_value(v, tags);
        }
    }
}

fn extract_tags_from_value(v: &Value, tags: &mut Vec<String>) {
    if let Some(s) = v.as_str() {
        if !s.is_empty() {
            tags.push(s.to_string());
        }
    } else if let Value::Tuple(tuple) = v {
        extract_tags_from_tuple(tuple, tags);
    }
}

fn inlines_to_plain(inlines: &[Inline]) -> String {
    let mut s = String::new();
    for inline in inlines {
        match inline {
            Inline::Text(t) => s.push_str(&t.value),
            Inline::Raw(t) => s.push_str(&t.value),
            Inline::SoftBreak(_) => s.push(' '),
            Inline::LineBreak(_) => s.push(' '),
            Inline::Element(el) => {
                if let Some(content) = &el.content {
                    s.push_str(&blocks_to_plain(content));
                }
            }
            // Not known until it is evaluated.
            Inline::Expr(_) | Inline::Hole(_) | Inline::TypeSlot(_) => {}
        }
    }
    s
}

/// [`inlines_to_plain`] over `Element.content`'s `Vec<Block>` shape --
/// `@tag[...]`'s content is inline-only in practice (a single `Paragraph`),
/// but this walks whatever shape actually parsed rather than assuming it.
fn blocks_to_plain(blocks: &[Block]) -> String {
    let mut s = String::new();
    for block in blocks {
        match block {
            Block::Paragraph(p) => s.push_str(&inlines_to_plain(&p.content)),
            Block::Element(el) => {
                if let Some(content) = &el.content {
                    s.push_str(&blocks_to_plain(content));
                }
            }
            Block::Section(sec) => {
                s.push_str(&inlines_to_plain(&sec.title));
                s.push_str(&blocks_to_plain(&sec.blocks));
            }
            Block::List(list) => s.push_str(&list_to_plain(list)),
            Block::Expr(_) | Block::Hole(_) | Block::TypeSlot(_) => {}
        }
    }
    s
}

fn list_to_plain(list: &List) -> String {
    let mut s = String::new();
    for item in &list.items {
        s.push_str(&blocks_to_plain(&item.content));
        if let Some(sub) = &item.sublist {
            s.push_str(&list_to_plain(sub));
        }
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;
    use tomet_ast::{Name, Paragraph, Text};
    use tomet_span::Span;
    use tomet_tree::element_new;

    #[test]
    fn extracts_tags_from_args_string() {
        let mut el = element_new(Name::bare("tag"));
        el.data.args = Some(Tuple::from_unnamed([Value::Scalar(
            tomet_scalar::Scalar::Text("rust".to_string()),
        )]));
        assert_eq!(extract_tags(el.as_view()), vec!["rust"]);
    }

    #[test]
    fn extracts_tags_from_args_seq() {
        let mut el = element_new(Name::bare("tag"));
        el.data.args = Some(Tuple::from_unnamed([
            Value::Scalar(tomet_scalar::Scalar::Text("rust".to_string())),
            Value::Scalar(tomet_scalar::Scalar::Text("tomet".to_string())),
        ]));
        assert_eq!(extract_tags(el.as_view()), vec!["rust", "tomet"]);
    }

    #[test]
    fn extracts_tags_from_content() {
        let mut el = element_new(Name::bare("tag"));
        el.content = Some(vec![Block::Paragraph(Paragraph::new(
            vec![Inline::Text(Text::new("docs", Span::dummy()))],
            Span::dummy(),
        ))]);
        assert_eq!(extract_tags(el.as_view()), vec!["docs"]);
    }
}
