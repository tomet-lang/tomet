use super::*;

#[test]
fn parses_section_with_attrs() {
    let doc = parse_document("=[ Hello ]{ id:header1 }\n").unwrap();
    match &doc.body[0] {
        Block::Section(s) => {
            assert_eq!(s.level, 1);
            assert_eq!(s.title, vec![Inline::Text("Hello".into())]);
            assert_eq!(
                s.data.meta,
                Some(Bindings::from_named(vec![(
                    "id".into(),
                    Value::Scalar(Scalar::Text("header1".into()))
                )]))
            );
        }
        other => panic!("expected section, got {other:?}"),
    }
}

#[test]
fn parses_link_with_order_free_groups() {
    let a = parse_document("@link(target:https://example.com)[Wiki]").unwrap();
    let b = parse_document("@link[Wiki](target:https://example.com)").unwrap();
    assert_eq!(a, b);
    match &a.body[0] {
        Block::Element(el) => {
            assert_eq!(el.name, Name::bare("link"));
            assert_eq!(
                el.data.args,
                Some(Tuple::from_named(vec![(
                    "target".into(),
                    Value::Scalar(Scalar::Text("https://example.com".into()))
                )]))
            );
            assert_eq!(el.content, wrap(vec![Inline::Text("Wiki".into())]));
        }
        other => panic!("expected element, got {other:?}"),
    }
}

#[test]
fn a_nameless_entry_in_a_value_group_is_rejected_with_advice() {
    let err = parse_document("@memo(){\n  (1)[ first ]\n  (2)[ second ]\n}\n").unwrap_err();
    assert_eq!(
        err.message,
        "a '{...}' group holds 'key: value' pairs only: give an element or a value a key (`key: @name(...)`), or write it in '(args)'"
    );
}

#[test]
fn parses_caution_as_typed_element_not_bare_bracket() {
    let doc = parse_document("@caution[ be careful ]\n").unwrap();
    match &doc.body[0] {
        Block::Element(el) => {
            assert_eq!(el.name, Name::bare("caution"));
            assert_eq!(el.content, wrap(vec![Inline::Text("be careful".into())]));
        }
        other => panic!("expected element, got {other:?}"),
    }
}

#[test]
fn an_element_folded_into_a_paragraph_still_takes_its_group_from_the_next_line() {
    // The second `@file` is the second line of a paragraph, an inline element,
    // and its `[content]` stands on the line after it all the same.
    let doc = parse_document("@dir(a)\n[ x ]\n@file(b)\n[ y ]\n").unwrap();
    let [Block::Paragraph(p)] = doc.body.as_slice() else {
        panic!("expected one paragraph, got {:?}", doc.body);
    };
    let elements: Vec<&Element> = p
        .content
        .iter()
        .filter_map(|i| match i {
            Inline::Element(el) => Some(el),
            _ => None,
        })
        .collect();
    assert_eq!(elements.len(), 2);
    assert!(elements.iter().all(|el| el.content.is_some()));
}

#[test]
fn an_angle_bracket_is_a_character_not_a_typed_element() {
    let doc = parse_document("<embed>[alt](https://example.com/pic.png)\n").unwrap();
    let [Block::Paragraph(p)] = doc.body.as_slice() else {
        panic!("expected a paragraph, got {:?}", doc.body);
    };
    assert!(matches!(p.content.first(), Some(Inline::Text(t)) if t.value.starts_with("<embed>")));
}

#[test]
fn a_name_must_be_ascii_to_start_an_element() {
    let doc = parse_document("@タグ\n").unwrap();
    assert!(matches!(doc.body.as_slice(), [Block::Paragraph(_)]));
}

#[test]
fn inline_nameless_entry_in_value_group_is_rejected() {
    let err = parse_document("@memo(){ (1)[ ひとつ ]{ id: a } }\n").unwrap_err();
    assert_eq!(
        err.message,
        "a '{...}' group holds 'key: value' pairs only: give an element or a value a key (`key: @name(...)`), or write it in '(args)'"
    );
}

/// A time of day is an element's positional argument, not a binding `07: 30`.
#[test]
fn a_time_of_day_is_a_positional_argument() {
    let doc = parse_document("@event(07:30, until: 12:00)\n").unwrap();
    let Block::Element(el) = &doc.body[0] else {
        panic!("expected an element, got {:?}", doc.body[0]);
    };
    let args = el.data.args.as_ref().expect("arguments");
    assert_eq!(
        args.unnamed().collect::<Vec<_>>(),
        [&Value::Scalar(Scalar::Text("07:30".into()))]
    );
    assert_eq!(
        args.get("until"),
        Some(&Value::Scalar(Scalar::Text("12:00".into())))
    );
}
