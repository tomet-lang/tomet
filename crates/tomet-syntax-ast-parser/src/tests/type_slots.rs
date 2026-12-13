//! Type seats (`<$type(args)>`), read by `parse_document` like any other syntax. See the `TypeSlot`
//! node of `tomet-ast`.

use super::expr::describe;
use super::*;
use tomet_ast::TypeSlot;

/// The one block-level seat of a document.
fn block_seat(src: &str) -> TypeSlot {
    let doc = parse_document(src).unwrap();
    match <[Block; 1]>::try_from(doc.body).expect("one block") {
        [Block::TypeSlot(seat)] => seat,
        [other] => panic!("expected one type slot, got {other:?}"),
    }
}

/// The one paragraph's inline run of a document.
fn inlines(src: &str) -> Vec<Inline> {
    let doc = parse_document(src).unwrap();
    match <[Block; 1]>::try_from(doc.body).expect("one block") {
        [Block::Paragraph(p)] => p.content,
        [other] => panic!("expected one paragraph, got {other:?}"),
    }
}

/// The type a seat holds, as a span-free string.
fn written(seat: &TypeSlot) -> String {
    describe(&seat.expr)
}

fn error_of(src: &str) -> String {
    parse_document(src)
        .expect_err(&format!("{src:?} is refused"))
        .message
}

#[test]
fn a_seat_holds_the_type_as_the_expression_it_is_written() {
    for (src, expected) in [
        ("<$uuid>", "Identifier(uuid)"),
        ("<$date>", "Identifier(date)"),
        ("<$catasto.git>", "Member(Identifier(catasto), git)"),
        (
            "<$catasto.git(optional: true)>",
            "Call(Member(Identifier(catasto), git), [NamedArg(optional, Bool(true))])",
        ),
        (
            "<$date(default: auto)>",
            "Call(Identifier(date), [NamedArg(default, Auto)])",
        ),
        (
            "<$list(string, length: 6)>",
            "Call(Identifier(list), [Identifier(string), NamedArg(length, Int(6))])",
        ),
        (
            r#"<$nanoid(length: 8, prefix: "note-", default: auto)>"#,
            r#"Call(Identifier(nanoid), [NamedArg(length, Int(8)), NamedArg(prefix, String("note-")), NamedArg(default, Auto)])"#,
        ),
        // A type inside a type.
        (
            "<$list(list(int), length: 2)>",
            "Call(Identifier(list), [Call(Identifier(list), [Identifier(int)]), NamedArg(length, Int(2))])",
        ),
        // The arguments are expressions: which are meaningful is not the AST's to say.
        (
            "<$x(a + b)>",
            "Call(Identifier(x), [(Identifier(a) + Identifier(b))])",
        ),
    ] {
        assert_eq!(written(&block_seat(src)), expected, "{src:?}");
    }
}

#[test]
fn a_name_and_a_call_with_no_arguments_are_two_written_forms() {
    assert_eq!(written(&block_seat("<$uuid>")), "Identifier(uuid)");
    assert_eq!(
        written(&block_seat("<$uuid()>")),
        "Call(Identifier(uuid), [])"
    );
    // And print as they were written.
    assert_eq!(block_seat("<$uuid>").to_string(), "<$uuid>");
    assert_eq!(block_seat("<$uuid()>").to_string(), "<$uuid()>");
}

#[test]
fn a_seat_prints_as_the_source_that_reads_back_as_it() {
    for src in [
        "<$uuid>",
        "<$uuid()>",
        "<$date(default: auto)>",
        "<$list(string, length: 6)>",
        r#"<$nanoid(length: 8, prefix: "note-", default: auto)>"#,
    ] {
        let seat = block_seat(src);
        assert_eq!(seat.to_string(), src);
        assert_eq!(block_seat(&seat.to_string()), seat);
    }
    // White space and line breaks inside the arguments are not kept: the canonical form is.
    assert_eq!(
        block_seat("<$list(\n  string,\n  length:   6\n)>").to_string(),
        "<$list(string, length: 6)>"
    );
}

#[test]
fn a_greater_than_in_the_arguments_does_not_end_the_seat() {
    let seat = block_seat(r#"<$nanoid(prefix: ">", length: 3)>"#);
    assert_eq!(
        written(&seat),
        r#"Call(Identifier(nanoid), [NamedArg(prefix, String(">")), NamedArg(length, Int(3))])"#
    );
    let seat = block_seat("<$x(a > b)>");
    assert_eq!(
        written(&seat),
        "Call(Identifier(x), [(Identifier(a) > Identifier(b))])"
    );
}

#[test]
fn a_block_seat_spans_the_box() {
    let src = "text\n\n<$list(string)>\n";
    let doc = parse_document(src).unwrap();
    let Some(Block::TypeSlot(seat)) = doc.body.last() else {
        panic!("expected a seat, got {:?}", doc.body);
    };
    assert!(seat.span.exact_eq(&Span::new(6, 21)));
    assert_eq!(&src[seat.span.start..seat.span.end], "<$list(string)>");
    // The type's own spans are in the document too.
    assert_eq!(
        &src[seat.expr.span.start..seat.expr.span.end],
        "list(string)"
    );
}

#[test]
fn a_seat_sits_in_running_text() {
    let items = inlines("id: <$uuid> and <$date(default: auto)> end");
    let [
        Inline::Text(a),
        Inline::TypeSlot(first),
        Inline::Text(b),
        Inline::TypeSlot(second),
        Inline::Text(c),
    ] = items.as_slice()
    else {
        panic!("expected text and two seats, got {items:?}");
    };
    assert_eq!(
        (a.value.as_str(), b.value.as_str(), c.value.as_str()),
        ("id: ", " and ", " end")
    );
    assert_eq!(written(first), "Identifier(uuid)");
    assert_eq!(
        written(second),
        "Call(Identifier(date), [NamedArg(default, Auto)])"
    );
    // Starting the line, with more text after it, it starts a paragraph.
    let items = inlines("<$uuid> is the id");
    assert!(matches!(
        items.as_slice(),
        [Inline::TypeSlot(_), Inline::Text(_)]
    ));
}

#[test]
fn a_seat_takes_no_content_after_it() {
    // `<$x>[t]` is a seat and the text `[t]`.
    let items = inlines("<$x>[t]");
    let [Inline::TypeSlot(seat), Inline::Text(text)] = items.as_slice() else {
        panic!("expected a seat and text, got {items:?}");
    };
    assert_eq!(written(seat), "Identifier(x)");
    assert_eq!(text.value, "[t]");
    // Nor a `{value}`, an id or an argument group.
    for after in ["{a: 1}", "#(id)", "(a)"] {
        let items = inlines(&format!("<$x>{after}"));
        assert!(
            matches!(items.as_slice(), [Inline::TypeSlot(_), Inline::Text(t)] if t.value == after),
            "{after:?}: {items:?}"
        );
    }
}

#[test]
fn a_seat_sits_where_a_value_goes() {
    let doc = parse_document("@card(<$date>)\n").unwrap();
    let [Block::Element(card)] = doc.body.as_slice() else {
        panic!("expected one element, got {:?}", doc.body);
    };
    let Some(Value::TypeSlot(seat)) = card.data.args.as_ref().and_then(|a| a.nth_unnamed(0)) else {
        panic!("expected a seat as the argument, got {:?}", card.data.args);
    };
    assert_eq!(written(seat), "Identifier(date)");

    let doc = parse_document("@card(created: <$date(default: auto)>, n: <$int>)\n").unwrap();
    let [Block::Element(card)] = doc.body.as_slice() else {
        panic!("expected one element, got {:?}", doc.body);
    };
    let Some(args) = &card.data.args else {
        panic!("expected named arguments, got {:?}", card.data.args);
    };
    assert!(matches!(args.get("created"), Some(Value::TypeSlot(_))));
    assert!(matches!(args.get("n"), Some(Value::TypeSlot(_))));

    // In a sequence and in a value group's pair.
    let doc = parse_document("@card((<$int>, <$string>)){ tags: <$list(string)> }\n").unwrap();
    let [Block::Element(card)] = doc.body.as_slice() else {
        panic!("expected one element, got {:?}", doc.body);
    };
    let Some(Value::Tuple(items)) = card.data.args.as_ref().and_then(|a| a.nth_unnamed(0)) else {
        panic!("expected a sequence, got {:?}", card.data.args);
    };
    assert!(items.unnamed().all(|v| matches!(v, Value::TypeSlot(_))));
    let Some(meta) = &card.data.meta else {
        panic!("expected a value group");
    };
    assert!(matches!(meta.get_value("tags"), Some(Value::TypeSlot(_))));
}

#[test]
fn a_seat_sits_in_the_content_of_an_element() {
    let doc = parse_document("@card[ <$string> ]\n").unwrap();
    let [Block::Element(card)] = doc.body.as_slice() else {
        panic!("expected one element, got {:?}", doc.body);
    };
    // Alone on its line inside the group, it is a block; `[ <$string> ]` is one line of text.
    let content = card.content.as_deref().unwrap();
    assert!(
        matches!(content, [Block::TypeSlot(_)])
            || matches!(content, [Block::Paragraph(p)] if matches!(p.content.as_slice(), [Inline::TypeSlot(_)])),
        "{content:?}"
    );

    let doc = parse_document("@card[\n  <$string>\n\n  more <$int>\n]\n").unwrap();
    let [Block::Element(card)] = doc.body.as_slice() else {
        panic!("expected one element, got {:?}", doc.body);
    };
    let content = card.content.as_deref().unwrap();
    assert!(matches!(content[0], Block::TypeSlot(_)), "{content:?}");
    assert!(matches!(&content[1], Block::Paragraph(_)));
}

#[test]
fn a_seat_in_a_heading_title_is_inline() {
    for src in ["=[ <$string> ]\n", "= <$string>\n"] {
        let doc = parse_document(src).unwrap();
        let [Block::Section(sec)] = doc.body.as_slice() else {
            panic!("expected a section, got {:?}", doc.body);
        };
        assert!(
            matches!(sec.title.as_slice(), [Inline::TypeSlot(seat)] if written(seat) == "Identifier(string)"),
            "{src:?}: {:?}",
            sec.title
        );
    }
    let doc = parse_document("== Name: <$string(default: none)>\n").unwrap();
    let [Block::Section(sec)] = doc.body.as_slice() else {
        panic!("expected a section");
    };
    assert!(matches!(
        sec.title.as_slice(),
        [Inline::Text(_), Inline::TypeSlot(_)]
    ));
}

#[test]
fn a_seat_in_a_list_item_is_inline() {
    let doc = parse_document("- <$int>\n- name <$string>\n").unwrap();
    let [Block::List(list)] = doc.body.as_slice() else {
        panic!("expected a list, got {:?}", doc.body);
    };
    let mut seats = 0;
    for item in &list.items {
        for block in &item.content {
            if let Block::Paragraph(p) = block {
                seats += p
                    .content
                    .iter()
                    .filter(|i| matches!(i, Inline::TypeSlot(_)))
                    .count();
            }
            if matches!(block, Block::TypeSlot(_)) {
                seats += 1;
            }
        }
    }
    assert_eq!(seats, 2);
}

/// How many type slots `parse_document` finds anywhere in `src`.
fn seats_in(src: &str) -> usize {
    let doc = parse_document(src).unwrap();
    let mut count = 0;
    tomet_tree::for_each_type_slot(&doc, |_| count += 1);
    count
}

#[test]
fn a_seat_is_found_wherever_content_goes() {
    for (src, expected) in [
        ("- <$int>", 1),
        ("- <$list(string, length: 2)> (a)", 1),
        ("== <$nanoid(length: 8)>", 1),
        ("=[ <$x(a: 1)> ]#(id)", 1),
        ("=[ <$string> ]", 1),
        ("@card[\n  <$string>\n]", 1),
        ("@card[\n  line <$int>\n\n  line <$date>\n]", 2),
        ("@callout\n| <$int> text\n| <$date>", 2),
        ("@ns.thing(a: [<$int>], b: <$date>)", 2),
        ("::meta(created: <$datetime(default: auto)>)", 1),
        ("*emphasis <$int>*", 1),
    ] {
        assert_eq!(seats_in(src), expected, "seats in `{src}`");
    }
}

#[test]
fn a_seat_is_not_an_element_nor_a_hole_nor_an_interpolation() {
    let doc = parse_document("<$meta>\n\n<$list(string)>\n").unwrap();
    let (mut elements, mut holes, mut interps) = (0, 0, 0);
    tomet_tree::for_each_element(&doc, |_| elements += 1);
    tomet_tree::for_each_hole(&doc, |_| holes += 1);
    tomet_tree::for_each_expr(&doc, |_| interps += 1);
    assert_eq!((elements, holes, interps), (0, 0, 0));
    assert_eq!(seats_in("<$meta>\n\n<$list(string)>\n"), 2);
}

#[test]
fn what_is_not_a_seat_is_text() {
    for src in [
        "cost <$5>",
        "<$ x>",
        "<$x >",
        "<$x",
        "<$>",
        "a <$ b",
        "<$x{a: 1}>",
        "<$x[t]>",
        "<$x#(id)>",
        "<$x(a)(b)>",
    ] {
        let doc = parse_document(src).unwrap_or_else(|e| panic!("`{src}` is never an error: {e}"));
        let mut seats = 0;
        tomet_tree::for_each_type_slot(&doc, |_| seats += 1);
        assert_eq!(seats, 0, "`{src}` has no seat");
    }
    // Escaped, a seat is text.
    let items = inlines("write \\<$date> for a date");
    assert!(
        matches!(items.as_slice(), [Inline::Text(t)] if t.value == "write <$date> for a date"),
        "{items:?}"
    );
}

/// A `(` that does not close is no seat, and it is not text: `$x(` reads as the head of an
/// interpolation whose arguments never end, so the document is refused, as `$x(a` is.
#[test]
fn a_seat_whose_paren_does_not_close_is_an_error_and_not_text() {
    for src in ["<$x(a>", "<$x(", "<$x(\"a>", "x <$x(a> y", "@a(<$x(a>)"] {
        assert!(parse_document(src).is_err(), "`{src}` is an error");
    }
    assert!(
        parse_document("$x(a").is_err(),
        "the same text without the `<`"
    );
}

#[test]
fn a_hole_and_a_name_tag_stay_what_they_were() {
    let items = inlines("a <?int> b <PATH> c <$int>");
    let kinds: Vec<&str> = items
        .iter()
        .map(|i| match i {
            Inline::Text(_) => "text",
            Inline::Hole(_) => "hole",
            Inline::TypeSlot(_) => "seat",
            other => panic!("unexpected {other:?}"),
        })
        .collect();
    // The name tag is text, in the run around it.
    assert_eq!(kinds, ["text", "hole", "text", "seat"]);
    assert!(matches!(&items[2], Inline::Text(t) if t.value == " b <PATH> c "));
}

#[test]
fn a_seat_that_is_not_a_type_is_refused_and_says_what_it_holds() {
    for src in ["<$true>", "<$none>", "<$false(a)>"] {
        let message = error_of(src);
        assert!(
            message.contains("a type slot holds a type"),
            "{src:?}: {message}"
        );
    }
}

#[test]
fn arguments_that_are_not_an_expression_are_refused() {
    for src in ["<$x(a b)>", "<$x(1 +)>", "<$x(,)>"] {
        let _ = error_of(src);
    }
}

#[test]
fn a_seat_is_no_entry_of_a_value_group() {
    // A `{...}` holds `key: value` pairs only; a type slot is a value, written as one.
    for src in ["@card(){ <$x> }\n", "@card(){\n  <$x>\n}\n"] {
        let message = error_of(src);
        assert!(
            message.contains("holds 'key: value' pairs only"),
            "{message}"
        );
    }
}

#[test]
fn a_seat_in_a_value_file_is_a_value() {
    let value = parse_value("a: <$date>, b: (<$int>)").unwrap();
    let Value::Tuple(entries) = value else {
        panic!("expected a tuple");
    };
    assert!(matches!(entries.get("a"), Some(Value::TypeSlot(_))));
    assert!(matches!(
        entries.get("b"),
        Some(Value::Tuple(items)) if items.len() == 1 && matches!(items.nth_unnamed(0), Some(Value::TypeSlot(_)))
    ));

    let file =
        parse_data_document("::kind(blueprint)\n\ncreated: <$date(default: auto)>\n").unwrap();
    let Some(Value::TypeSlot(seat)) = file.body.get_value("created") else {
        panic!("expected a seat, got {:?}", file.body.get("created"));
    };
    // Its place is in the file, not in the body.
    let src = "::kind(blueprint)\n\ncreated: <$date(default: auto)>\n";
    assert_eq!(
        &src[seat.span.start..seat.span.end],
        "<$date(default: auto)>"
    );
}

#[test]
fn list_seats_with_sequence_defaults() {
    for (src, expected_desc, expected_print) in [
        (
            r#"<$list(string, default: ("a", "b"))>"#,
            r#"Call(Identifier(list), [Identifier(string), NamedArg(default, Seq([String("a"), String("b")]))])"#,
            r#"<$list(string, default: ("a", "b"))>"#,
        ),
        (
            "<$list(string, default: ())>",
            "Call(Identifier(list), [Identifier(string), NamedArg(default, Seq([]))])",
            "<$list(string, default: ())>",
        ),
        (
            r#"<$list(string, default: ("a",))>"#,
            r#"Call(Identifier(list), [Identifier(string), NamedArg(default, Seq([String("a")]))])"#,
            r#"<$list(string, default: ("a",))>"#,
        ),
        (
            r#"<$list(string, default: ("a"))>"#,
            r#"Call(Identifier(list), [Identifier(string), NamedArg(default, Group(String("a")))])"#,
            r#"<$list(string, default: ("a"))>"#,
        ),
    ] {
        let seat = block_seat(src);
        assert_eq!(written(&seat), expected_desc, "{src}");
        assert_eq!(seat.to_string(), expected_print, "{src}");
    }
}

#[test]
fn unclosed_type_seat_paren_is_refused() {
    for src in ["<$x(a>", "<$x(", "<$x(\"a>"] {
        assert!(parse_document(src).is_err(), "{src:?} must be refused");
    }
}

#[test]
fn type_seat_as_tuple_entry_key_lowers_and_rejects_duplicates() {
    let val = crate::parse_value("(<$string>: <$int>)").unwrap();
    let Value::Tuple(tuple) = val else {
        panic!("expected tuple, got {val:?}");
    };
    assert_eq!(tuple.len(), 1);
    let (key, member) = tuple.bindings().nth(0).unwrap();
    assert_eq!(
        key.as_type_slot().map(|s| s.to_string()).as_deref(),
        Some("<$string>")
    );
    assert!(matches!(
        member.as_value(),
        Some(Value::TypeSlot(seat)) if seat.to_string() == "<$int>"
    ));

    // Duplicate type slot key is rejected.
    assert!(crate::parse_value("(<$string>: 1, <$string>: 2)").is_err());

    // Type seat key in a `{...}` group is rejected.
    assert!(parse_document("@card{ <$string>: 1 }\n").is_err());
}

#[test]
fn type_slot_scope_heads_and_dotted_paths_lower_and_merge() {
    // `<$string> { a: <$int> }` lowers as `Member::Scope` keyed by `EntryKey::TypeSlot`.
    let val = crate::parse_value("(<$string> { a: <$int> })").unwrap();
    let Value::Tuple(tuple) = val else {
        panic!("expected tuple, got {val:?}");
    };
    assert_eq!(tuple.len(), 1);
    let (key, member) = tuple.bindings().nth(0).unwrap();
    assert_eq!(
        key.as_type_slot().map(|s| s.to_string()).as_deref(),
        Some("<$string>")
    );
    let scope = member.as_scope().expect("expected Member::Scope");
    assert_eq!(scope.spans().len(), 1);
    assert!(matches!(
        scope.get_value("a"),
        Some(Value::TypeSlot(s)) if s.to_string() == "<$int>"
    ));

    // Re-opening `<$string> { ... }` merges into one Scope with 2 spans.
    let merged = crate::parse_value("(<$string> { a: <$int> }, <$string> { b: <$bool> })").unwrap();
    let Value::Tuple(tuple) = merged else {
        panic!("expected tuple, got {merged:?}");
    };
    assert_eq!(tuple.len(), 1);
    let (_, member) = tuple.bindings().nth(0).unwrap();
    let scope = member.as_scope().expect("expected merged Scope");
    assert_eq!(scope.spans().len(), 2);
    assert!(scope.get("a").is_some());
    assert!(scope.get("b").is_some());

    // `<$string>.enable: <$bool>` desugars to `<$string> { enable: <$bool> }` and merges with `<$string> { ... }`.
    let desugared =
        crate::parse_value("(<$string>.enable: <$bool>, <$string> { a: <$int> })").unwrap();
    let Value::Tuple(tuple) = desugared else {
        panic!("expected tuple, got {desugared:?}");
    };
    assert_eq!(tuple.len(), 1);
    let (key, member) = tuple.bindings().nth(0).unwrap();
    assert_eq!(
        key.as_type_slot().map(|s| s.to_string()).as_deref(),
        Some("<$string>")
    );
    let scope = member.as_scope().expect("expected merged Scope");
    assert_eq!(scope.spans().len(), 1);
    assert!(matches!(
        scope.get_value("enable"),
        Some(Value::TypeSlot(s)) if s.to_string() == "<$bool>"
    ));
    assert!(matches!(
        scope.get_value("a"),
        Some(Value::TypeSlot(s)) if s.to_string() == "<$int>"
    ));

    // Mixed dotted paths: `a.<$string> { x: 1 }` and `<$string>.sub { y: 2 }`.
    let mixed = crate::parse_value("(a.<$string> { x: 1 }, <$string>.sub { y: 2 })").unwrap();
    let Value::Tuple(tuple) = mixed else {
        panic!("expected tuple, got {mixed:?}");
    };
    let a_scope = tuple.get_scope("a").expect("scope a");
    let (_, inner_slot_member) = a_scope.bindings().nth(0).unwrap();
    assert_eq!(
        inner_slot_member
            .as_scope()
            .and_then(|s| s.get_value("x")),
        Some(&Value::Scalar(tomet_scalar::Scalar::Int(1)))
    );
    let (slot_key, slot_member) = tuple.bindings().nth(1).unwrap();
    assert_eq!(
        slot_key.as_type_slot().map(|s| s.to_string()).as_deref(),
        Some("<$string>")
    );
    let sub_scope = slot_member
        .as_scope()
        .and_then(|s| s.get_scope("sub"))
        .expect("nested sub scope");
    assert_eq!(
        sub_scope.get_value("y"),
        Some(&Value::Scalar(tomet_scalar::Scalar::Int(2)))
    );

    // Dotted type slot `<$ns.type> { a: 1 }` and `<$float(1.5)> { a: 1 }` must NOT split on dots inside the slot.
    for (src, expected_key) in [
        ("(<$ns.type> { a: 1 })", "<$ns.type>"),
        ("(<$float(1.5)> { a: 1 })", "<$float(1.5)>"),
    ] {
        let val = crate::parse_value(src).unwrap();
        let Value::Tuple(tuple) = val else {
            panic!("expected tuple for {src}");
        };
        assert_eq!(tuple.len(), 1);
        let (key, member) = tuple.bindings().nth(0).unwrap();
        assert_eq!(
            key.as_type_slot().map(|s| s.to_string()).as_deref(),
            Some(expected_key)
        );
        assert!(member.as_scope().and_then(|s| s.get("a")).is_some());
    }
}

#[test]
fn type_slot_scopes_and_paths_rejected_in_cotomet_and_meta() {
    // Cotomet (pure data) rejects type slots in scope heads and dotted paths.
    for src in [
        "<$string> { a: 1 }\n",
        "<$string>.enable: true\n",
        "a.<$string> { x: 1 }\n",
        "a.<$string>: 1\n",
    ] {
        assert!(
            crate::parse_cotomet_document(src).is_err(),
            "cotomet must reject {src:?}"
        );
    }

    // `{...}` meta groups reject type slots anywhere (single key, dotted path, scope head, nested).
    for src in [
        "@card{ <$string> { a: 1 } }\n",
        "@card{ <$string>.a: 1 }\n",
        "@card{ a.<$string>: 1 }\n",
        "@card{ a.<$string> { b: 1 } }\n",
        "@card{ a { <$string>: 1 } }\n",
        "@card{ a { <$string> { b: 1 } } }\n",
    ] {
        assert!(
            parse_document(src).is_err(),
            "meta group must reject {src:?}"
        );
    }
}
