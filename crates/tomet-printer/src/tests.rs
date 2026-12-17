use super::*;
use crate::value::render_value_inner_with_config;
use tomet_ast::{Block, Data, Document, Inline, Name, Paragraph, Section, Text, Tuple, Value};
use tomet_config::FormatConfig;
use tomet_scalar::Scalar;
use tomet_span::Span;
use tomet_style::{ContentLayout, GroupOrder, ParagraphSeparator};
use tomet_tree::element_new;

#[test]
fn test_printer_config_space_inside_brackets() {
    let doc = tomet_ast_parser::parse_document("=[Title]\n").unwrap();
    let cfg = PrinterConfig {
        format: FormatConfig {
            section_brackets: Some(tomet_style::BracketSpacing::Padded),
            ..Default::default()
        },
        ..Default::default()
    };
    let printed = document_to_tmt_with_config(&doc, &cfg);
    assert!(printed.contains("=[ Title ]"));
}

#[test]
fn test_printer_config_section_title_bare() {
    let doc = tomet_ast_parser::parse_document("=[Title]\n").unwrap();
    let cfg = PrinterConfig {
        format: FormatConfig {
            section_title: Some(tomet_style::SectionTitleStyle::Bare),
            ..Default::default()
        },
        ..Default::default()
    };
    let printed = document_to_tmt_with_config(&doc, &cfg);
    assert!(printed.contains("= Title"));
}

#[test]
fn nested_inline_heading_does_not_reserialize_as_hash_sugar() {
    // `@heading(2)[...]` nested inside another element's content must
    // round-trip as a plain `@heading(...)` element, never as `##[...]`
    // -- only `render_block`'s top-level dispatch special-cases
    // headings; the shared, recursively-called `render_element` has no
    // heading arm at all (mirrors `tomet-html`/
    // `tomet-markdown`'s equivalent nested-heading tests).
    let doc = tomet_ast_parser::parse_document("@memo[@heading(2)[Nested]]\n").unwrap();
    let printed = document_to_tmt(&doc);
    assert!(!printed.contains("##["), "got: {printed:?}");
    assert!(printed.contains("@heading(2)[Nested]"), "got: {printed:?}");
}

#[test]
fn a_namespaced_declaration_round_trips_as_written() {
    for src in [
        "::catasto.upstream(commonfiles)\n",
        "::ng.direction(down)\n",
        "::std.kind(note)\n",
        "::std.meta(title: T)\n",
    ] {
        let doc = tomet_ast_parser::parse_document(src).unwrap();
        assert_eq!(document_to_tmt(&doc), src);
    }
}

#[test]
fn a_named_connect_round_trips_on_a_plain_element() {
    let doc = tomet_ast_parser::parse_document("@section[ x ]::rule(allow: (card))\n").unwrap();
    let printed = document_to_tmt(&doc);
    assert!(printed.contains(":rule(allow: (card))"), "got: {printed:?}");
}

#[test]
fn stacked_connects_round_trip_in_order() {
    let doc = tomet_ast_parser::parse_document("@x(a: 1)::as(y)::rule(allow: (card))\n").unwrap();
    let printed = document_to_tmt(&doc);
    assert!(
        printed.contains(":as(y)::rule(allow: (card))"),
        "got: {printed:?}"
    );
}

#[test]
fn a_named_connect_round_trips_on_a_heading() {
    let doc = tomet_ast_parser::parse_document("=[ h ]::rule(allow: (card))\n").unwrap();
    let printed = document_to_tmt(&doc);
    assert!(printed.contains(":rule(allow: (card))"), "got: {printed:?}");
}

/// Defensive coverage for the early-returning special cases in
/// `render_element` (`hr`/`raw`/`callout`), which would otherwise
/// silently drop a `connects` field the parser never actually attaches
/// to them in practice today -- a `::rule(...)` after e.g. a raw block is
/// syntactically legal even if unlikely. (`::meta` is a declaration, which
/// takes no connect.)
#[test]
fn connects_survive_the_specially_printed_kinds() {
    for src in [
        "@hr()::rule(allow: (card))\n",
        "@raw[x]::rule(allow: (card))\n",
    ] {
        let doc = tomet_ast_parser::parse_document(src).unwrap();
        let el = match &doc.body[0] {
            Block::Element(el) => el,
            other => panic!("expected element, got {other:?}"),
        };
        assert_eq!(el.connects.len(), 1, "source: {src:?}, doc: {doc:?}");
        let printed = document_to_tmt(&doc);
        assert!(
            printed.contains(":rule(allow: (card))"),
            "source: {src:?}, got: {printed:?}"
        );
    }
}

#[test]
fn connects_survive_a_specially_styled_callout() {
    let doc = tomet_ast_parser::parse_document("@callout(info)[x]::rule(allow: (card))\n").unwrap();
    let cfg = PrinterConfig {
        format: FormatConfig {
            callout_content_style: Some(ContentLayout::Block),
            ..Default::default()
        },
        ..Default::default()
    };
    let printed = document_to_tmt_with_config(&doc, &cfg);
    assert!(printed.contains(":rule(allow: (card))"), "got: {printed:?}");
}

#[test]
fn test_none_value_rendering() {
    let rendered =
        render_value_inner_with_config(&Value::Scalar(Scalar::None), &PrinterConfig::default());
    assert_eq!(rendered, "none");
}

#[test]
fn inline_raw_prints_as_backticks() {
    let doc = tomet_ast_parser::parse_document("call `foo()` now\n").unwrap();
    let printed = document_to_tmt(&doc);
    assert_eq!(printed.trim(), "call `foo()` now");
}

#[test]
fn test_group_order_content_first() {
    let mut el = element_new(Name::bare("link"));
    el.data.args = Some(Tuple::from_unnamed([Value::Scalar(Scalar::Text(
        "https://example.com".to_string(),
    ))]));
    el.content = Some(vec![Block::Paragraph(Paragraph::new(
        vec![Inline::Text("Example".into())],
        Span::dummy(),
    ))]);

    let doc = Document::new(Vec::new(), vec![Block::Element(el)], Span::dummy());

    let mut config = PrinterConfig {
        format: tomet_config::FormatConfig {
            group_order: Some(GroupOrder::ContentFirst),
            ..Default::default()
        },
        ..Default::default()
    };
    let printed = document_to_tmt_with_config(&doc, &config);
    assert_eq!(printed.trim(), "@link[Example](\"https://example.com\")");

    config.format.group_order = Some(GroupOrder::ArgsFirst);
    let printed_args_first = document_to_tmt_with_config(&doc, &config);
    assert_eq!(
        printed_args_first.trim(),
        "@link(\"https://example.com\")[Example]"
    );

    let config_link_only = PrinterConfig {
        format: tomet_config::FormatConfig {
            link_group_order: Some(GroupOrder::ContentFirst),
            ..Default::default()
        },
        ..Default::default()
    };
    let printed_link_only = document_to_tmt_with_config(&doc, &config_link_only);
    assert_eq!(
        printed_link_only.trim(),
        "@link[Example](\"https://example.com\")"
    );
}

#[test]
fn test_tag_printing() {
    let doc = tomet_ast_parser::parse_document("@tag(rust, tomet)\n").expect("valid doc");
    let printed = document_to_tmt(&doc);
    assert_eq!(printed.trim(), "@tag(rust, tomet)");
}

#[test]
fn test_id_printing_is_tight_on_a_plain_element_but_spaced_on_a_section() {
    // A plain element's own groups all attach tight to each other
    // (no spaces between `(args)[content]{value}`), and `#(id)`
    // matches that -- but a section already puts a space before its
    // own trailing `{value}` for readability, and `#(id)` matches
    // *that* convention there instead, for the same reason.
    let doc = tomet_ast_parser::parse_document("@memo(a: 1)#(myid)\n").expect("valid doc");
    assert_eq!(document_to_tmt(&doc).trim(), "@memo(a: 1)#(myid)");

    let doc = tomet_ast_parser::parse_document("=[ Title ]#(intro)\n").expect("valid doc");
    assert_eq!(document_to_tmt(&doc).trim(), "=[Title] #(intro)");
}

#[test]
fn test_old_hash_tag_sugar_prints_as_plain_text() {
    let doc = tomet_ast_parser::parse_document("#(rust, tomet)\n").expect("valid doc");
    let printed = document_to_tmt(&doc);
    assert_eq!(printed.trim(), "#(rust, tomet)");
}

#[test]
fn test_section_blocks_blank_lines() {
    let sec = Section {
        level: 1,

        title: vec![Inline::Text("Title".into())],

        data: Data {
            args: None,
            meta: None,
        },

        id: None,

        connects: Vec::new(),

        blocks: vec![
            Block::Paragraph(tomet_ast::Paragraph::new(
                vec![Inline::Text("Paragraph 1".into())],
                Span::dummy(),
            )),
            Block::Paragraph(tomet_ast::Paragraph::new(
                vec![Inline::Text("Paragraph 2".into())],
                Span::dummy(),
            )),
        ],

        span: Span::dummy(),
    };
    let doc = Document::new(Vec::new(), vec![Block::Section(sec)], Span::dummy());
    let printed = document_to_tmt(&doc);
    assert_eq!(printed, "=[Title]\nParagraph 1\n\nParagraph 2\n");
}

#[test]
fn test_headingless_section_printing() {
    let sec = Section {
        level: 1,

        title: Vec::new(),

        data: Data {
            args: None,
            meta: None,
        },

        id: None,

        connects: Vec::new(),

        blocks: vec![Block::Paragraph(tomet_ast::Paragraph::new(
            vec![Inline::Text("Content".into())],
            Span::dummy(),
        ))],

        span: Span::dummy(),
    };
    let doc = Document::new(Vec::new(), vec![Block::Section(sec)], Span::dummy());
    let printed = document_to_tmt(&doc);
    assert_eq!(printed, "=\nContent\n");
}

/// Formatting must not change what a document says: `1.10` stays `1.10`, it
/// does not become the `1.1` an `f64` prints.
#[test]
fn a_number_reading_would_change_is_printed_as_written() {
    let src = "::meta(rev: 1.10, ratio: 2.5, big: 12345678901234567890, zero: -0)\n\n@x(1.10)\n";
    let doc = tomet_ast_parser::parse_document(src).unwrap();
    let printed = document_to_tmt_with_config(&doc, &PrinterConfig::default());
    for kept in [
        "rev: 1.10",
        "ratio: 2.5",
        "big: 12345678901234567890",
        "zero: -0",
        "@x(1.10)",
    ] {
        assert!(printed.contains(kept), "{kept} in {printed}");
    }
    let again = tomet_ast_parser::parse_document(&printed).unwrap();
    assert_eq!(
        document_to_tmt_with_config(&again, &PrinterConfig::default()),
        printed
    );
}

#[test]
fn a_semicolon_that_is_text_at_the_start_of_a_line_is_printed_with_a_backslash() {
    // A bare `;` at the start of a line would break the block when read back,
    // so a text `;` there is written `\;` -- after a soft break and at the
    // start of a paragraph alike. In the middle of a line it needs nothing.
    for src in ["a\n\\;b\n", "\\;a\n", "a;b\n"] {
        let doc = tomet_ast_parser::parse_document(src).unwrap();
        let printed = document_to_tmt(&doc);
        assert_eq!(printed, src, "{src:?}");
        let again = tomet_ast_parser::parse_document(&printed).unwrap();
        assert_eq!(again.body.len(), doc.body.len(), "{src:?}");
    }
}

#[test]
fn escaped_line_start_constructs_round_trip() {
    for src in [
        "\\;a\n",
        "a\n\\;b\n",
        "\\= Heading\n",
        "\\==[Title]\n",
        "\\---\n",
        "\\- item\n",
        "\\-. ordered\n",
        "\\``not line raw\n",
        "\\```not fence\n",
        "\\::meta(a: 1)\n",
        "\\@standalone\n",
        "first line\n\\= second line\n\\- third line\n\\---\n",
    ] {
        let before = tomet_ast_parser::parse_document(src)
            .unwrap_or_else(|e| panic!("{src:?} failed to parse: {e}"));
        let printed = document_to_tmt(&before);
        let after = tomet_ast_parser::parse_document(&printed).unwrap_or_else(|e| {
            panic!("{src:?} printed as {printed:?}, which failed to parse: {e}")
        });
        assert_eq!(
            before, after,
            "{src:?} printed as {printed:?} and read back differently"
        );
    }
}

#[test]
fn escaped_inline_constructs_round_trip() {
    for src in [
        "\\*em*\n",
        "*em\\*\n",
        "\\**strong**\n",
        "**strong\\**\n",
        "\\_em_\n",
        "\\__strong__\n",
        "\\~~strike~~\n",
        "use \\`code\\` literally\n",
        "text \\// not a comment\n",
        "text \\/* not a block comment */\n",
        "call \\@name(x) and \\@tag[y]{z: 1} here\n",
        "value \\$(x) and \\$fn(1)\n",
        "hole \\<?slot> and \\<?(n)>\n",
        "seat \\<$date> and \\<$list(string, length: 6)> and \\<$5>\n",
        "@note[a \\[ b \\] c]\n",
        "literal \\\\* and \\\\\n",
        "unmarked <PATH> and snake_case_ident and me@example.com stay plain\n",
    ] {
        let before = tomet_ast_parser::parse_document(src)
            .unwrap_or_else(|e| panic!("{src:?} failed to parse: {e}"));
        let printed = document_to_tmt(&before);
        let after = tomet_ast_parser::parse_document(&printed).unwrap_or_else(|e| {
            panic!("{src:?} printed as {printed:?}, which failed to parse: {e}")
        });
        assert_eq!(
            before, after,
            "{src:?} printed as {printed:?} and read back differently"
        );
    }
}

#[test]
fn text_shaped_like_a_type_seat_is_printed_escaped() {
    // Plain text, as an AST that was never source can hold it, is printed so that it reads back as
    // the same text, and not as a seat.
    for text in [
        "<$date>",
        "<$list(string, length: 6)>",
        // The `$` of an interpolation after the `<` is escaped on its own.
        "<$f(x)>",
        "a <$uuid> b",
        "<$5>",
    ] {
        let doc = Document::new(
            Vec::new(),
            vec![Block::Paragraph(Paragraph::new(
                vec![Inline::Text(Text::new(text, Span::dummy()))],
                Span::dummy(),
            ))],
            Span::dummy(),
        );
        let printed = document_to_tmt(&doc);
        assert!(
            printed.contains("\\<"),
            "{text:?} is printed as {printed:?}"
        );
        let after = tomet_ast_parser::parse_document(&printed).unwrap_or_else(|e| {
            panic!("{text:?} printed as {printed:?}, which failed to parse: {e}")
        });
        let [Block::Paragraph(p)] = after.body.as_slice() else {
            panic!(
                "{text:?} printed as {printed:?}, which reads as {:?}",
                after.body
            );
        };
        assert!(
            matches!(p.content.as_slice(), [Inline::Text(t)] if t.value == text),
            "{text:?} printed as {printed:?} and read back as {:?}",
            p.content
        );
    }
}

#[test]
fn type_seats_round_trip() {
    for src in [
        // A block of its own.
        "<$uuid>\n",
        "<$uuid()>\n",
        "<$date(default: auto)>\n",
        // In running text.
        "id: <$uuid> and <$list(string, length: 6)> end\n",
        "<$uuid> starts the line\n",
        // After a seat the text is text: nothing attaches to it.
        "<$x>[t] and <$x>(a) and <$x>{b: 1}\n",
        // As a value.
        "@card(created: <$datetime(default: auto)>, n: <$nanoid(length: 8, prefix: \"note-\")>)\n",
        "@card(<$date>)\n",
        "@card((<$int>, <$string>)){ tags: <$list(string)> }\n",
        "::meta(id: <$uuid(default: auto)>)\n",
        // In a heading, a list and the content of an element.
        "=[ <$string> ]\n",
        "== Name: <$string>\n",
        "- <$int>\n- name <$string>\n- <$list(string, length: 2)> {a: 1}\n",
        "== <$nanoid(length: 8)>\n",
        "=[ <$x(a: 1)> ]#(id)\n",
        "@card[\n<$string>\n\nmore <$int>\n]\n",
        // A `>` inside the arguments.
        "<$nanoid(prefix: \">\")>\n",
    ] {
        let before = tomet_ast_parser::parse_document(src)
            .unwrap_or_else(|e| panic!("{src:?} failed to parse: {e}"));
        let printed = document_to_tmt(&before);
        let after = tomet_ast_parser::parse_document(&printed).unwrap_or_else(|e| {
            panic!("{src:?} printed as {printed:?}, which failed to parse: {e}")
        });
        assert_eq!(
            before, after,
            "{src:?} printed as {printed:?} and read back differently"
        );
        // Printed twice, the same.
        assert_eq!(document_to_tmt(&after), printed, "{src:?}");
    }
}

#[test]
fn a_string_shaped_like_a_type_seat_is_printed_quoted() {
    for src in [
        "@a(\"<$date>\")\n",
        "@a(k: \"x <$list(int)> y\")\n",
        "::meta(t: \"<$uuid()>\")\n",
    ] {
        let before = tomet_ast_parser::parse_document(src).unwrap();
        let printed = document_to_tmt(&before);
        assert_eq!(printed, src, "{src:?}");
        assert_eq!(tomet_ast_parser::parse_document(&printed).unwrap(), before);
    }
}

#[test]
fn a_name_and_a_call_with_no_arguments_stay_two_forms_when_printed() {
    assert_eq!(
        document_to_tmt(&tomet_ast_parser::parse_document("<$uuid>").unwrap()),
        "<$uuid>\n"
    );
    assert_eq!(
        document_to_tmt(&tomet_ast_parser::parse_document("<$uuid()>").unwrap()),
        "<$uuid()>\n"
    );
}

#[test]
fn a_block_value_in_a_group_keeps_every_block_it_holds() {
    // `::macro(name: [ ... ])` is a `{...}` group, whose `key: [...]` values are printed with
    // every block they hold, not as paragraph inlines only (an element in one would come out as `[]`).
    for src in [
        "::macro(card: [ @card(title: $(1))[ $(2) ] ])\n",
        "::macro(two: [\none $(1)\n\n@card[ x ]\n])\n",
        "::macro(note: [ Note: $(msg) ])\n",
    ] {
        let before = tomet_ast_parser::parse_document(src).unwrap();
        let printed = document_to_tmt(&before);
        assert!(!printed.contains("[]"), "{src:?} printed as {printed:?}");
        let after = tomet_ast_parser::parse_document(&printed).expect("the print reparses");
        assert_eq!(before, after, "{src:?} printed as {printed:?}");
        assert_eq!(
            document_to_tmt(&after),
            printed,
            "{src:?}: printing is not stable"
        );
    }
}

// --- a nexus is always printed on a primary group --------------------------

/// An element with neither `(args)` nor `[content]` is printed `@name()`: bare, or with only its
/// `{value}`, `#(id)` or a `::connect`, it would not read back.
#[test]
fn an_element_without_a_primary_group_is_printed_with_an_empty_one() {
    let value = tomet_ast::Bindings::from_named([("a".to_string(), Value::Scalar(Scalar::Int(1)))]);

    let bare = element_new(Name::bare("memo"));
    let mut with_value = element_new(Name::bare("memo"));
    with_value.data.meta = Some(value.clone());
    let mut with_id = element_new(Name::bare("memo"));
    with_id.id = Some(tomet_ast::Id("x".into()));
    let mut with_connect = element_new(Name::bare("memo"));
    with_connect.connects.push(tomet_ast::Connect {
        name: Name::bare("rule"),
        data: Data {
            args: Some(Tuple::from_named([(
                "k".to_string(),
                Value::Scalar(Scalar::Int(1)),
            )])),
            meta: None,
        },
        content: None,
        span: Span::dummy(),
    });

    for (el, expected) in [
        (bare, "@memo()"),
        (with_value, "@memo(){ a: 1 }"),
        (with_id, "@memo()#(x)"),
        (with_connect, "@memo()::rule(k: 1)"),
    ] {
        let doc = Document::new(Vec::new(), vec![Block::Element(el)], Span::dummy());
        let printed = document_to_tmt(&doc);
        assert_eq!(printed.trim(), expected);
        let again = tomet_ast_parser::parse_document(&printed).expect(expected);
        assert!(matches!(&again.body[0], Block::Element(_)), "{expected}");
    }
}

#[test]
fn an_element_that_has_a_primary_group_gets_no_extra_one() {
    for src in ["@memo(a: 1)\n", "@memo[x]\n", "@memo(a: 1){ b: 2 }#(i)\n"] {
        let doc = tomet_ast_parser::parse_document(src).unwrap();
        assert_eq!(document_to_tmt(&doc), src);
    }
}

#[test]
fn a_named_connect_is_printed_on_a_primary_group() {
    let mut el = element_new(Name::bare("memo"));
    el.data.args = Some(Tuple::from_named([(
        "a".to_string(),
        Value::Scalar(Scalar::Int(1)),
    )]));
    el.connects.push(tomet_ast::Connect {
        name: Name::bare("rule"),
        data: Data {
            args: None,
            meta: Some(tomet_ast::Bindings::from_named([(
                "k".to_string(),
                Value::Scalar(Scalar::Int(1)),
            )])),
        },
        content: None,
        span: Span::dummy(),
    });
    let doc = Document::new(Vec::new(), vec![Block::Element(el)], Span::dummy());
    let printed = document_to_tmt(&doc);
    assert_eq!(printed.trim(), "@memo(a: 1)::rule(){ k: 1 }");
    let again = tomet_ast_parser::parse_document(&printed).unwrap();
    let Block::Element(back) = &again.body[0] else {
        panic!("expected an element")
    };
    assert_eq!(back.connects.len(), 1);
}

#[test]
fn a_callout_without_a_primary_group_is_printed_with_an_empty_one() {
    for style in ["expanded", "block", "box"] {
        let cfg = PrinterConfig {
            format: FormatConfig {
                callout_content_style: ContentLayout::from_name(style),
                ..Default::default()
            },
            ..Default::default()
        };
        let doc = Document::new(
            Vec::new(),
            vec![Block::Element(element_new(Name::bare("callout")))],
            Span::dummy(),
        );
        let printed = document_to_tmt_with_config(&doc, &cfg);
        assert_eq!(printed.trim(), "@callout()", "{style}");
        assert!(
            tomet_ast_parser::parse_document(&printed).is_ok(),
            "{style}"
        );
    }
}

#[test]
fn a_declaration_without_a_primary_group_is_printed_with_an_empty_one() {
    let decl = tomet_ast::Attribute {
        name: Name::bare("thing"),
        args: None,
        content: None,
        id: None,
        span: Span::dummy(),
    };
    let doc = Document::new(vec![decl], Vec::new(), Span::dummy());
    let printed = document_to_tmt(&doc);
    assert_eq!(printed.trim(), "::thing()");
    assert_eq!(
        tomet_ast_parser::parse_document(&printed)
            .unwrap()
            .header
            .len(),
        1
    );
}

/// `@hr` has its own spelling, `---`; with a group it has none, and is a nexus like any other.
#[test]
fn a_thematic_break_is_printed_as_dashes_and_never_as_a_bare_hr() {
    for src in ["---\n", "---[ title ]---\n", "@hr()\n"] {
        let doc = tomet_ast_parser::parse_document(src).unwrap();
        let printed = document_to_tmt(&doc);
        assert!(
            !printed.contains("@hr\n") && !printed.trim_end().ends_with("@hr"),
            "{printed:?}"
        );
        let again = tomet_ast_parser::parse_document(&printed).unwrap();
        assert!(matches!(&again.body[0], Block::Element(el) if el.name == Name::bare("hr")));
    }
    let mut hr = element_new(Name::bare("hr"));
    hr.data.meta = Some(tomet_ast::Bindings::from_named([(
        "a".to_string(),
        Value::Scalar(Scalar::Int(1)),
    )]));
    let doc = Document::new(Vec::new(), vec![Block::Element(hr)], Span::dummy());
    assert_eq!(document_to_tmt(&doc).trim(), "@hr(){ a: 1 }");
}

/// A nexus with a primary group and a pipe run, a nameless connect, and the sugar kept for the
/// forms that are not nexuses all print back as they were read.
#[test]
fn the_forms_that_stay_valid_round_trip() {
    for src in [
        "@table\n| a | b\n",
        "@el(a: 1)::meta(b: 2)\n",
        "- item ::meta(a: 1)\n",
        "= heading {a: 1}\n",
        "- #(id)\n",
        "==#(id)\n",
    ] {
        let doc = tomet_ast_parser::parse_document(src).unwrap_or_else(|e| panic!("{src:?}: {e}"));
        let printed = document_to_tmt(&doc);
        let again = tomet_ast_parser::parse_document(&printed)
            .unwrap_or_else(|e| panic!("{src:?} printed as {printed:?}: {e}"));
        assert_eq!(document_to_tmt(&again), printed, "{src:?}");
    }
}

// --- declarations are printed on their parentheses -----------------------------

/// The twelve standard declarations that hold their content in `(...)` are printed as
/// `::name(...)`, in the same shape they were read, and the print reads back to the same tree.
#[test]
fn a_declaration_of_entries_is_printed_in_parentheses_and_reads_back() {
    for src in [
        "::meta(title: Hello, draft: true)\n",
        "::meta()\n",
        "::macro(gh: \"https://x/$(1)\")\n",
        "::macro()\n",
        "::var(n: (type: int, default: 3))\n",
        "::format(link: (no_space: true))\n",
        "::field(tags: (type: list(string)))\n",
        "::workspace(ignore: (a, b))\n",
        "::export(type: html)\n",
        "::blueprint(daily: @file(b.tmt))\n",
        "::vocabulary(deck: @file(deck.tmt))\n",
        "::dictionary(tomet: @file(dict.tmt))\n",
        "::migration(source: obsidian)\n",
        "::element(card: (), ref: ())\n",
    ] {
        let before = tomet_ast_parser::parse_document(src).unwrap();
        let printed = document_to_tmt(&before);
        assert_eq!(printed, src, "{src:?} is printed as written");
        let after = tomet_ast_parser::parse_document(&printed).expect("the print reparses");
        assert_eq!(before.header[0].args, after.header[0].args, "{src:?}");
    }
}

/// A declaration says what it holds in its parentheses, the header of a vocabulary or a blueprint
/// included.
#[test]
fn a_declaration_header_is_printed_in_its_parentheses() {
    for src in [
        "::vocabulary(deck, version: 1.0.0, open: true)\n",
        "::blueprint(note, description: \"A note\")\n",
    ] {
        let before = tomet_ast_parser::parse_document(src).unwrap();
        let printed = document_to_tmt(&before);
        assert_eq!(printed, src, "{src:?} is printed as written");
        assert_eq!(tomet_ast_parser::parse_document(&printed).unwrap(), before);
    }
}

/// A declaration built with no group at all is still printed so that it reads back: `::meta()`.
#[test]
fn a_declaration_without_a_group_is_printed_with_an_empty_one() {
    let doc = Document::new(
        vec![tomet_tree::attribute_new("macro")],
        Vec::new(),
        Span::dummy(),
    );
    assert_eq!(document_to_tmt(&doc), "::macro()\n");
}

fn printed_with_separator(src: &str, separator: Option<ParagraphSeparator>) -> String {
    let doc = tomet_ast_parser::parse_document(src).unwrap();
    let cfg = PrinterConfig {
        format: FormatConfig {
            paragraph_separator: separator,
            ..Default::default()
        },
        ..Default::default()
    };
    let printed = document_to_tmt_with_config(&doc, &cfg);
    // Whichever way the paragraphs are set off, they read back as the same document.
    assert_eq!(
        tomet_ast_parser::parse_document(&printed).unwrap(),
        doc,
        "printed: {printed:?}"
    );
    printed
}

#[test]
fn paragraphs_are_set_off_by_a_blank_line_unless_a_semicolon_is_asked_for() {
    let src = "a\n\nb\n\nc\n";
    assert_eq!(printed_with_separator(src, None), "a\n\nb\n\nc\n");
    assert_eq!(
        printed_with_separator(src, Some(ParagraphSeparator::Blank)),
        "a\n\nb\n\nc\n"
    );
    assert_eq!(
        printed_with_separator(src, Some(ParagraphSeparator::Semicolon)),
        "a\n;b\n;c\n"
    );
}

#[test]
fn a_semicolon_also_sets_off_the_elements_that_stand_like_a_paragraph() {
    let src = "a\n\n@file(x)\n\n@file(y)\n";
    assert_eq!(
        printed_with_separator(src, Some(ParagraphSeparator::Semicolon)),
        "a\n;@file(x)\n;@file(y)\n"
    );
}

#[test]
fn a_semicolon_inside_a_section_sets_off_its_paragraphs_but_not_the_heading() {
    let printed = printed_with_separator(
        "=[ t ]\n\na\n\nb\n\n=[ u ]\n\nc\n",
        Some(ParagraphSeparator::Semicolon),
    );
    assert!(printed.contains("a\n;b\n"), "got: {printed:?}");
    assert!(!printed.contains(";=["), "got: {printed:?}");
    assert!(!printed.contains(";c"), "got: {printed:?}");
}

#[test]
fn a_list_keeps_its_blank_line_when_a_semicolon_is_asked_for() {
    let src = "a\n\n- x\n\nb\n";
    assert_eq!(
        printed_with_separator(src, Some(ParagraphSeparator::Semicolon)),
        printed_with_separator(src, None)
    );
}

#[test]
fn a_paragraph_that_starts_with_a_semicolon_is_still_escaped_after_one() {
    let printed = printed_with_separator("a\n\n\\;b\n", Some(ParagraphSeparator::Semicolon));
    assert_eq!(printed, "a\n;\\;b\n");
}

#[test]
fn type_seat_entry_key_roundtrips_through_printer() {
    let src = "::macro(m: (<$string>: <$int>))\n";
    let doc = tomet_ast_parser::parse_document(src).unwrap();
    let printed = crate::document_to_tmt(&doc);
    assert_eq!(printed, src);
}

#[test]
fn type_slot_scope_prints_bare_not_quoted_and_roundtrips() {
    let inline_src = "::type(<$string> { a: <$int> })\n";
    let doc = tomet_ast_parser::parse_document(inline_src).unwrap();
    let printed = crate::document_to_tmt(&doc);
    assert_eq!(printed, inline_src);
    assert!(!printed.contains("\"<$string>\""));

    let multiline_src = "::type(<$string> {\n  a: <$int>\n  b: (\n    c {\n      d: [\n        one\n\n        two\n      ]\n    }\n  )\n})\n";
    let doc2 = tomet_ast_parser::parse_document(multiline_src).unwrap();
    let printed2 = crate::document_to_tmt(&doc2);
    assert!(
        printed2.contains("<$string> {"),
        "expected bare `<$string> {{` in:\n{printed2}"
    );
    assert!(!printed2.contains("\"<$string>\""));
    let reparsed = tomet_ast_parser::parse_document(&printed2).unwrap();
    assert_eq!(crate::document_to_tmt(&reparsed), printed2);
}

fn printed_with_format(src: &str, format: FormatConfig) -> String {
    let doc = tomet_ast_parser::parse_document(src).unwrap();
    let cfg = PrinterConfig {
        format,
        ..Default::default()
    };
    document_to_tmt_with_config(&doc, &cfg)
}

#[test]
fn section_blank_before_true_and_false() {
    let src = "intro\n\n=[One]\nbody\n\n=[Two]\n";
    assert_eq!(
        printed_with_format(
            src,
            FormatConfig {
                section_blank_before: Some(true),
                ..Default::default()
            }
        ),
        "intro\n\n=[One]\nbody\n\n=[Two]\n"
    );
    assert_eq!(
        printed_with_format(
            src,
            FormatConfig {
                section_blank_before: Some(false),
                ..Default::default()
            }
        ),
        "intro\n=[One]\nbody\n=[Two]\n"
    );
}

#[test]
fn section_blank_after_true_and_false_including_nested_and_empty_sections() {
    // Non-empty section with body paragraph
    let src = "=[One]\nbody\n\n=[Two]\n";
    assert_eq!(
        printed_with_format(
            src,
            FormatConfig {
                section_blank_after: Some(true),
                ..Default::default()
            }
        ),
        "=[One]\n\nbody\n\n=[Two]\n"
    );
    assert_eq!(
        printed_with_format(
            src,
            FormatConfig {
                section_blank_after: Some(false),
                ..Default::default()
            }
        ),
        "=[One]\nbody\n\n=[Two]\n"
    );

    // Nested sections: consecutive headings follow section_blank_before.or(section_blank_after).unwrap_or(true)
    let nested = "=[Outer]\n==[Inner]\nbody\n";
    assert_eq!(
        printed_with_format(
            nested,
            FormatConfig {
                section_blank_before: Some(false),
                section_blank_after: Some(true),
                ..Default::default()
            }
        ),
        "=[Outer]\n==[Inner]\n\nbody\n"
    );
    assert_eq!(
        printed_with_format(
            nested,
            FormatConfig {
                section_blank_before: None,
                section_blank_after: Some(false),
                ..Default::default()
            }
        ),
        "=[Outer]\n==[Inner]\nbody\n"
    );

    // Empty section at end of document: no trailing blank line even when section.blank_after = true
    let empty_end = "=[Empty]\n";
    assert_eq!(
        printed_with_format(
            empty_end,
            FormatConfig {
                section_blank_after: Some(true),
                ..Default::default()
            }
        ),
        "=[Empty]\n"
    );

    // Empty section followed by sibling section: uses section_blank_before.or(section_blank_after).unwrap_or(true)
    let two_empty = "=[A]\n=[B]\n";
    assert_eq!(
        printed_with_format(
            two_empty,
            FormatConfig {
                section_blank_before: None,
                section_blank_after: Some(false),
                ..Default::default()
            }
        ),
        "=[A]\n=[B]\n"
    );
    assert_eq!(
        printed_with_format(
            two_empty,
            FormatConfig {
                section_blank_before: Some(false),
                section_blank_after: Some(true),
                ..Default::default()
            }
        ),
        "=[A]\n=[B]\n"
    );
    assert_eq!(
        printed_with_format(
            two_empty,
            FormatConfig {
                section_blank_before: Some(true),
                section_blank_after: Some(false),
                ..Default::default()
            }
        ),
        "=[A]\n\n=[B]\n"
    );
}

#[test]
fn attribute_blank_between_true_and_false() {
    let src = "::meta(title: T)\n::use(foo)\n\nbody\n";
    assert_eq!(
        printed_with_format(
            src,
            FormatConfig {
                attribute_blank_between: Some(true),
                ..Default::default()
            }
        ),
        "::meta(title: T)\n\n::use(foo)\n\nbody\n"
    );
    assert_eq!(
        printed_with_format(
            src,
            FormatConfig {
                attribute_blank_between: Some(false),
                ..Default::default()
            }
        ),
        "::meta(title: T)\n::use(foo)\n\nbody\n"
    );
}

#[test]
fn attribute_blank_after_true_and_false_and_section_precedence() {
    let para_src = "::meta(title: T)\n\nbody\n";
    assert_eq!(
        printed_with_format(
            para_src,
            FormatConfig {
                attribute_blank_after: Some(true),
                ..Default::default()
            }
        ),
        "::meta(title: T)\n\nbody\n"
    );
    assert_eq!(
        printed_with_format(
            para_src,
            FormatConfig {
                attribute_blank_after: Some(false),
                ..Default::default()
            }
        ),
        "::meta(title: T)\nbody\n"
    );

    // Precedence: section.blank_before overrides attribute.blank_after when first body block is Section
    let sec_src = "::meta(title: T)\n\n=[Heading]\nbody\n";
    assert_eq!(
        printed_with_format(
            sec_src,
            FormatConfig {
                attribute_blank_after: Some(true),
                section_blank_before: Some(false),
                ..Default::default()
            }
        ),
        "::meta(title: T)\n=[Heading]\nbody\n"
    );
    assert_eq!(
        printed_with_format(
            sec_src,
            FormatConfig {
                attribute_blank_after: Some(false),
                section_blank_before: Some(true),
                ..Default::default()
            }
        ),
        "::meta(title: T)\n\n=[Heading]\nbody\n"
    );
    assert_eq!(
        printed_with_format(
            sec_src,
            FormatConfig {
                attribute_blank_after: Some(false),
                section_blank_before: None,
                ..Default::default()
            }
        ),
        "::meta(title: T)\n=[Heading]\nbody\n"
    );
}

#[test]
fn trailing_newline_normalization_for_empty_and_non_empty_documents() {
    let empty_doc = Document::new(Vec::new(), Vec::new(), Span::dummy());
    assert_eq!(document_to_tmt(&empty_doc), "");

    let only_empty_para = Document::new(
        Vec::new(),
        vec![Block::Paragraph(Paragraph::new(Vec::new(), Span::dummy()))],
        Span::dummy(),
    );
    assert_eq!(document_to_tmt(&only_empty_para), "");

    let decl_only = tomet_ast_parser::parse_document("::meta(title: T)\n\n\n").unwrap();
    assert_eq!(document_to_tmt(&decl_only), "::meta(title: T)\n");
}

#[test]
fn element_name_no_space_setting() {
    let mut elements = std::collections::BTreeMap::new();
    elements.insert(
        "cite".to_string(),
        tomet_config::ElementConfig {
            no_space: Some(tomet_style::ColonSpacing::Tight),
            ..Default::default()
        },
    );
    let format = FormatConfig {
        elements,
        ..Default::default()
    };

    let src = "@cite(target: key) and @link(target: \"url:https://example.com\")\n";
    let printed = printed_with_format(src, format);
    assert_eq!(
        printed,
        "@cite(target:key) and @link(target: \"url:https://example.com\")\n"
    );
}

#[test]
fn content_to_tmt_is_the_text_between_the_brackets() {
    let doc =
        tomet_ast_parser::parse_document("@quote[ one\n  two `[x]` | y\n\n  three ]\n").unwrap();
    let tomet_ast::Block::Element(el) = &doc.body[0] else {
        panic!("an element: {:?}", doc.body[0]);
    };
    let text = crate::content_to_tmt(el.content.as_deref().unwrap(), &PrinterConfig::default());
    assert_eq!(text, "one\ntwo `[x]` | y\n\nthree");
}

#[test]
fn an_element_in_a_value_slot_keeps_its_id() {
    let doc = tomet_ast_parser::parse_document("::meta(a: @x(1)[c]{k: 1}#(i1))\n").unwrap();
    let a = doc.header[0].args.as_ref().unwrap().get("a").unwrap();
    assert_eq!(
        crate::value_to_tmt(a, &PrinterConfig::default()),
        "@x(1)[c]{k: 1}#(i1)"
    );
}

fn pipe_config() -> PrinterConfig {
    let mut cfg = PrinterConfig::default();
    cfg.format.elements.insert(
        "event".to_string(),
        tomet_config::ElementConfig {
            content_style: Some(ContentLayout::Pipe),
            ..Default::default()
        },
    );
    cfg.format.list_multiline_style_content = Some(ContentLayout::Pipe);
    cfg
}

/// Prints what `src` parses to with `cfg`, checks that it is `src` again, and that it reads back
/// as the same document.
fn assert_prints_as_written(src: &str, cfg: &PrinterConfig) {
    let doc = tomet_ast_parser::parse_document(src).unwrap();
    let printed = document_to_tmt_with_config(&doc, cfg);
    assert_eq!(printed, src);
    let again = tomet_ast_parser::parse_document(&printed).unwrap();
    assert_eq!(document_to_tmt_with_config(&again, cfg), printed);
}

#[test]
fn a_piped_element_writes_its_groups_on_its_line_and_its_content_as_a_run() {
    assert_prints_as_written(
        "@event(title: Wake){ k: 1 }#(wake)::linked(other)\n| Take the train.\n|\n| Bring an umbrella.\n",
        &pipe_config(),
    );
}

#[test]
fn a_piped_element_in_running_text_keeps_its_brackets() {
    let doc = tomet_ast_parser::parse_document("Before @event[one\ntwo] after.\n").unwrap();
    let printed = document_to_tmt_with_config(&doc, &pipe_config());
    assert!(printed.contains("@event[one\ntwo]"), "{printed}");
}

#[test]
fn a_piped_list_item_writes_its_run_after_its_groups() {
    assert_prints_as_written("- | one\n  | two\n", &pipe_config());
    assert_prints_as_written("- { k: 1 }#(i)| one\n              | two\n", &pipe_config());
}
