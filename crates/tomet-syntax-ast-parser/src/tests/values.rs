use super::*;

#[test]
fn parses_flat_map() {
    let v = parse_value("title: value\ntags: (a, b)").unwrap();
    assert_eq!(
        v,
        Value::Tuple(Tuple::from_named(vec![
            ("title".into(), Value::Scalar(Scalar::Text("value".into()))),
            (
                "tags".into(),
                Value::Tuple(Tuple::from_unnamed(vec![
                    Value::Scalar(Scalar::Text("a".into())),
                    Value::Scalar(Scalar::Text("b".into()))
                ]))
            ),
        ]))
    );
}

/// There is no `[a, b]` list literal -- `(a, b)` is the sole
/// spelling for a sequence. `[`/`]` in a value position isn't a parse error
/// either, though: it means block content (`Value::Blocks`, the same
/// grammar as an element's own `[content]`), so `[a, b]` parses, but as
/// one paragraph of plain text `"a, b"`, not a two-item list.
#[test]
fn a_bracket_value_parses_as_block_content_not_a_list() {
    let v = parse_value("tags: [a, b]").unwrap();
    let Value::Tuple(entries) = v else {
        panic!("expected a tuple, got {v:?}");
    };
    let Some(Value::Blocks(blocks)) = entries.get("tags") else {
        panic!("expected block content, got {:?}", entries.get("tags"));
    };
    match first_para(blocks) {
        [Inline::Text(t)] => assert_eq!(t.value, "a, b"),
        other => panic!("expected a single text run, got {other:?}"),
    }
}

/// `@name(...)` in a value position parses to `Value::Element`, not
/// the inert `Value::Constructor` `list(...)`/`enum(...)` use -- the `@`
/// is what says "a real, classifiable element", and `try_parse_call`
/// never matches it anyway (`@` isn't a name-start character).
#[test]
fn at_sigiled_call_in_a_value_position_is_an_element() {
    let v = parse_value(r#"icon: @doc.icon("triangle", pkg:"lucide")"#).unwrap();
    let Value::Tuple(entries) = v else {
        panic!("expected a tuple, got {v:?}");
    };
    let Some(Value::Element(el)) = entries.get("icon") else {
        panic!(
            "expected an embedded element, got {:?}",
            entries.get("icon")
        );
    };
    assert_eq!(el.name, tomet_ast::Name::namespaced("doc", "icon"));
    assert_eq!(
        el.data.args,
        Some(
            Tuple::try_from_parts(
                [Value::Scalar(Scalar::Text("triangle".to_string()))],
                [(
                    EntryKey::Name("pkg".into()),
                    Member::Value(Value::Scalar(Scalar::Text("lucide".to_string()))),
                )],
            )
            .unwrap()
        )
    );
}

/// An embedded element can take `[content]` and `(args)`.
#[test]
fn an_embedded_element_with_content_is_accepted() {
    let v = parse_value(r#"link: @link(ref:"doc")[Guide]"#).unwrap();
    let Value::Tuple(entries) = v else {
        panic!("expected tuple");
    };
    let Some(Value::Element(el)) = entries.get("link") else {
        panic!("expected element");
    };
    assert_eq!(el.name, Name::bare("link"));
    assert!(el.data.args.is_some());
    assert!(el.content.is_some());
}

/// A quoted positional value parses as the string it quotes wherever it
/// stands in the group: as its sole value, first among several entries,
/// or after a `key:` entry, without the quote marks baked into the
/// Positional values must appear before named entries in a tuple.
/// `@doc.icon("star", pkg:"lucide")` is valid; `@doc.icon(pkg:"lucide", "star")` is rejected.
#[test]
fn positional_values_must_come_before_named_entries() {
    assert_eq!(
        parse_value(r#""star", pkg:"lucide""#).unwrap(),
        Value::Tuple(
            Tuple::try_from_parts(
                [Value::Scalar(Scalar::Text("star".into()))],
                [(
                    EntryKey::Name("pkg".into()),
                    Member::Value(Value::Scalar(Scalar::Text("lucide".into()))),
                )],
            )
            .unwrap()
        )
    );
    let err = parse_value(r#"pkg:"lucide", "star""#).unwrap_err();
    assert!(
        err.to_string()
            .contains("a value without a name must come before the named ones")
    );
}

#[test]
fn parses_scalars() {
    assert_eq!(parse_value("42").unwrap(), Value::Scalar(Scalar::Int(42)));
    assert_eq!(
        parse_value("-3.5").unwrap(),
        Value::Scalar(Scalar::Float(-3.5))
    );
    assert_eq!(
        parse_value("true").unwrap(),
        Value::Scalar(Scalar::Bool(true))
    );
    assert_eq!(parse_value("none").unwrap(), Value::Scalar(Scalar::None));
    assert_eq!(parse_value("auto").unwrap(), Value::Scalar(Scalar::Auto));
    assert_eq!(
        parse_value("hello").unwrap(),
        Value::Scalar(Scalar::Text("hello".into()))
    );
    let err = parse_value("null").expect_err("null is an error");
    assert!(err.to_string().contains("write `none`"));
}

#[test]
fn a_bare_paren_group_is_a_sequence() {
    let s = |t: &str| Value::Scalar(Scalar::Text(t.into()));
    let seq = |items: Vec<Value>| Value::Tuple(Tuple::from_unnamed(items));
    // Empty, one element (no trailing comma needed), several.
    assert_eq!(parse_value("()").unwrap(), seq(vec![]));
    assert_eq!(parse_value("(card)").unwrap(), seq(vec![s("card")]));
    assert_eq!(
        parse_value("(card, ns.mycard)").unwrap(),
        seq(vec![s("card"), s("ns.mycard")])
    );
    // Nested, and a map or a scalar of another type as an element.
    assert_eq!(
        parse_value("(a, (b))").unwrap(),
        seq(vec![s("a"), seq(vec![s("b")])])
    );
    assert_eq!(
        parse_value("((a), (b, c), ())").unwrap(),
        seq(vec![
            seq(vec![s("a")]),
            seq(vec![s("b"), s("c")]),
            seq(vec![])
        ])
    );
    assert_eq!(
        parse_value("((k: 1), 2, \"q\")").unwrap(),
        seq(vec![
            Value::Tuple(Tuple::from_named(vec![(
                "k".into(),
                Value::Scalar(Scalar::Int(1))
            )])),
            Value::Scalar(Scalar::Int(2)),
            s("q"),
        ])
    );
    // As the value of a key.
    assert_eq!(
        parse_value("allow: (card)").unwrap(),
        Value::Tuple(Tuple::from_named(vec![(
            "allow".into(),
            seq(vec![s("card")])
        )]))
    );
    assert_eq!(
        parse_value("a: ()\nb: (1,\n  2)").unwrap(),
        Value::Tuple(Tuple::from_named(vec![
            ("a".into(), seq(vec![])),
            (
                "b".into(),
                seq(vec![
                    Value::Scalar(Scalar::Int(1)),
                    Value::Scalar(Scalar::Int(2))
                ])
            ),
        ]))
    );
}

/// `list(...)` is a type (`type: list(string)`), not a value: it stays a
/// `Call` for the type reader, and no sequence reader takes it.
#[test]
fn a_list_call_is_not_a_sequence() {
    assert_eq!(
        parse_value("list(card)").unwrap(),
        Value::Constructor(
            "list".into(),
            Tuple::from_unnamed(vec![Value::Scalar(Scalar::Text("card".into()))])
        )
    );
    assert_eq!(
        parse_value("type: list(string)").unwrap(),
        Value::Tuple(Tuple::from_named(vec![(
            "type".into(),
            Value::Constructor(
                "list".into(),
                Tuple::from_unnamed(vec![Value::Scalar(Scalar::Text("string".into()))])
            )
        )]))
    );
}

#[test]
fn a_paren_tuple_at_value_position_takes_named_and_unnamed_entries() {
    let v = parse_value("k: (a: 1)").unwrap();
    let Value::Tuple(t) = v else { panic!() };
    let Some(Value::Tuple(inner)) = t.get("k") else {
        panic!()
    };
    assert_eq!(inner.get("a"), Some(&Value::Scalar(Scalar::Int(1))));

    let v = parse_value("k: (a, b: 2)").unwrap();
    let Value::Tuple(t) = v else { panic!() };
    let Some(Value::Tuple(inner)) = t.get("k") else {
        panic!()
    };
    assert_eq!(
        inner.nth_unnamed(0),
        Some(&Value::Scalar(Scalar::Text("a".into())))
    );
    assert_eq!(inner.get("b"), Some(&Value::Scalar(Scalar::Int(2))));

    let v = parse_value("(x: 1)").unwrap();
    let Value::Tuple(inner) = v else { panic!() };
    assert_eq!(inner.get("x"), Some(&Value::Scalar(Scalar::Int(1))));
}

#[test]
fn a_sequence_is_a_whole_value() {
    for src in ["k: (a) b", "k: (a)(b)", "k: (a) (b)"] {
        assert!(parse_value(src).is_err(), "{src:?}");
    }
}

/// The parser resolves exactly the literal constructors (`string`,
/// `int`, `float`); any other callee is left as an inert `Value::Constructor` for
/// `tomet-semantics` to judge.
#[test]
fn only_the_literal_constructors_are_resolved() {
    assert_eq!(
        parse_value("enum(card)").unwrap(),
        Value::Constructor(
            "enum".into(),
            Tuple::from_unnamed(vec![Value::Scalar(Scalar::Text("card".into()))])
        )
    );
    assert_eq!(
        parse_value("k: int(\"5\")").unwrap(),
        Value::Tuple(Tuple::from_named(vec![(
            "k".into(),
            Value::Scalar(Scalar::Int(5))
        )]))
    );
    assert_eq!(
        parse_value("k: string(1.50)").unwrap(),
        Value::Tuple(Tuple::from_named(vec![(
            "k".into(),
            Value::Scalar(Scalar::Text("1.50".into()))
        )]))
    );
}

#[test]
fn a_name_without_a_trailing_paren_is_still_a_plain_scalar() {
    assert_eq!(
        parse_value("card-name").unwrap(),
        Value::Scalar(Scalar::Text("card-name".into()))
    );
}

#[test]
fn preserves_colon_in_url_values() {
    let v = parse_value("url: https://example.com/path").unwrap();
    assert_eq!(
        v,
        Value::Tuple(Tuple::from_named(vec![(
            "url".into(),
            Value::Scalar(Scalar::Text("https://example.com/path".into()))
        )]))
    );
}

/// A time of day (`07:30`) is one value wherever it stands, in a list as well as after a key. A
/// number key is written with a space after its `:`.
#[test]
fn a_time_of_day_is_one_value_and_not_a_binding() {
    let text = |s: &str| Value::Scalar(Scalar::Text(s.into()));
    assert_eq!(
        parse_value("times: (07:30, 12:00:15.5)\nat: 07:30").unwrap(),
        Value::Tuple(Tuple::from_named(vec![
            (
                "times".into(),
                Value::Tuple(Tuple::from_unnamed(vec![text("07:30"), text("12:00:15.5")]))
            ),
            ("at".into(), text("07:30")),
        ]))
    );
    assert_eq!(
        parse_value("(07: 30)").unwrap(),
        Value::Tuple(Tuple::from_named([(
            "07".into(),
            Value::Scalar(Scalar::Int(30))
        )]))
    );
    // Not the shape of a time: a one-digit hour, or a third digit, keeps the number key.
    assert_eq!(
        parse_value("(7:30)").unwrap(),
        Value::Tuple(Tuple::from_named([(
            "7".into(),
            Value::Scalar(Scalar::Int(30))
        )]))
    );
    assert_eq!(
        parse_value("(07:300)").unwrap(),
        Value::Tuple(Tuple::from_named([(
            "07".into(),
            Value::Scalar(Scalar::Int(300))
        )]))
    );
}

/// A quoted key is a map key (`cotomet` reads it, the tomet value grammar
/// delegates to it), so a path can key an entry in a document's `{...}` data
/// and in its `(args)` as well as in a standalone cotomet file.
#[test]
fn a_quoted_key_is_a_map_key() {
    let v = parse_value("\"tmtroot/a.tmt\": ../x\nplain: 1").unwrap();
    assert_eq!(
        v,
        Value::Tuple(Tuple::from_named(vec![
            (
                "tmtroot/a.tmt".into(),
                Value::Scalar(Scalar::Text("../x".into()))
            ),
            ("plain".into(), Value::Scalar(Scalar::Int(1))),
        ]))
    );
}

#[test]
fn bare_integer_and_quoted_numeric_keys_are_the_same_key() {
    assert_eq!(
        parse_value("(5: x)").unwrap(),
        Value::Tuple(Tuple::from_named([(
            "5".into(),
            Value::Scalar(Scalar::Text("x".into()))
        )]))
    );
    assert_eq!(
        parse_value("(\"5\": x)").unwrap(),
        Value::Tuple(Tuple::from_named([(
            "5".into(),
            Value::Scalar(Scalar::Text("x".into()))
        )]))
    );
    assert_eq!(
        parse_value("(404: x)").unwrap(),
        Value::Tuple(Tuple::from_named([(
            "404".into(),
            Value::Scalar(Scalar::Text("x".into()))
        )]))
    );

    // true, false, none, auto as keys work as text keys
    assert_eq!(
        parse_value("(true: 1, false: 2, none: 3, auto: 4)").unwrap(),
        Value::Tuple(Tuple::from_named([
            ("true".into(), Value::Scalar(Scalar::Int(1))),
            ("false".into(), Value::Scalar(Scalar::Int(2))),
            ("none".into(), Value::Scalar(Scalar::Int(3))),
            ("auto".into(), Value::Scalar(Scalar::Int(4))),
        ]))
    );
}

/// A quoted string that is not followed by `:` is still a value.
#[test]
fn a_quoted_string_without_a_colon_is_still_a_value() {
    assert_eq!(
        parse_value("\"a/b\"").unwrap(),
        Value::Scalar(Scalar::Text("a/b".into()))
    );
}

/// A map holds a named key once, however it is spelled: in `(args)`, which
/// shares `cotomet`'s map body, and in an element's `{...}` group, which has a
/// loop of its own.
#[test]
fn a_repeated_key_is_an_error_in_args_and_in_a_group() {
    for src in ["::meta(a: 1, a: 2)\n", "@memo(){\n  a: 1\n  a: 2\n}\n"] {
        let err = parse_document(src).unwrap_err().to_string();
        assert!(err.contains("duplicate key `a`"), "{src:?}: {err}");
    }
    for src in ["::meta(a: 1, b: 2)\n", "@memo(){\n  a: 1\n  b: 2\n}\n"] {
        assert!(parse_document(src).is_ok(), "{src:?}");
    }
}

/// `key: | prose` is block content as a value, the `|content` run an
/// element's trailing prose already uses. The text after the marker is
/// prose: a `,` or `}` in it does not end the entry, and the entries that
/// follow still parse.
#[test]
fn a_pipe_value_is_block_content_that_commas_do_not_end() {
    let v = parse_value("about: | One rule, with {braces} and a comma.\nnext: 1").unwrap();
    let Value::Tuple(entries) = v else {
        panic!("expected a tuple, got {v:?}");
    };
    assert_eq!(entries.len(), 2, "{entries:?}");
    assert_eq!(entries.item(0).unwrap().name(), Some("about"));
    let Some(Value::Blocks(blocks)) = entries.item(0).unwrap().as_value() else {
        panic!("expected block content, got {:?}", entries.item(0));
    };
    match first_para(blocks) {
        [Inline::Text(t)] => assert_eq!(t.value, "One rule, with {braces} and a comma."),
        other => panic!("expected a single text run, got {other:?}"),
    }
    assert_eq!(entries.item(1).unwrap().name(), Some("next"));
}

/// Continuation lines line up their `|` under the first one, as an
/// element's trailing prose does; the next line without a marker is the
/// next entry.
#[test]
fn a_pipe_value_continues_on_aligned_pipe_lines() {
    let src = "about: | first line\n       | second line\nnext: 1";
    let Value::Tuple(entries) = parse_value(src).unwrap() else {
        panic!("expected a tuple");
    };
    assert_eq!(entries.len(), 2, "{entries:?}");
    let Some(Value::Blocks(blocks)) = entries.item(0).unwrap().as_value() else {
        panic!("expected block content");
    };
    let text: String = first_para(blocks)
        .iter()
        .map(|i| match i {
            Inline::Text(t) => t.value.clone(),
            Inline::SoftBreak(_) => "\n".to_string(),
            other => panic!("unexpected {other:?}"),
        })
        .collect();
    assert_eq!(text, "first line\nsecond line");
    assert_eq!(entries.item(1).unwrap().name(), Some("next"));
}

/// The shape a vocabulary writes: a pipe value among the keys of nested
/// maps, closed by `)` on the line after it.
#[test]
fn a_pipe_value_inside_nested_maps() {
    let src = "args: (\n  id: (\n    type: string\n    about: | The id.\n  )\n)";
    let Value::Tuple(entries) = parse_value(src).unwrap() else {
        panic!("expected a tuple");
    };
    let Some(Value::Tuple(args)) = entries.get("args") else {
        panic!("expected args tuple");
    };
    let Some(Value::Tuple(id)) = args.get("id") else {
        panic!("expected id tuple");
    };
    assert_eq!(
        id.bindings().named().map(|(k, _)| k).collect::<Vec<_>>(),
        ["type", "about"]
    );
    assert!(matches!(id.get("about"), Some(Value::Blocks(_))));
}

/// A number that reading would change keeps the text it was written as, in
/// an element's arguments as anywhere else a value stands: `1.10` is not `1.1`.
/// What the JSON grammar does not call a number is a string, as it always was.
#[test]
fn a_number_reading_would_change_keeps_its_text_in_an_argument() {
    for (src, want) in [
        ("1.10", Value::Scalar(Scalar::Number("1.10".into()))),
        ("1e3", Value::Scalar(Scalar::Number("1e3".into()))),
        ("-0", Value::Scalar(Scalar::Number("-0".into()))),
        ("1.5", Value::Scalar(Scalar::Float(1.5))),
        ("2024", Value::Scalar(Scalar::Int(2024))),
        ("1.10.0", Value::Scalar(Scalar::Text("1.10.0".into()))),
        (
            "2026-10-25",
            Value::Scalar(Scalar::Text("2026-10-25".into())),
        ),
    ] {
        let doc = parse_document(&format!("@x({src})\n")).unwrap();
        let Some(Block::Element(el)) = doc.body.first() else {
            panic!("{src}: expected an element, got {:?}", doc.body);
        };
        assert_eq!(el.data.args, Some(Tuple::from_unnamed(vec![want])), "{src}");
    }
}

#[test]
fn parse_value_accepts_interpolation_with_span() {
    let src = "key: $macro.vocab(\"writ\", \"1.0.0\")\n";
    let file = parse_value(src).unwrap();
    let Value::Tuple(entries) = file else {
        panic!("expected a tuple, got {:?}", file);
    };
    assert_eq!(entries.len(), 1);
    let Some(Value::Expr(interp)) = entries.get("key") else {
        panic!("expected an interpolation, got {:?}", entries.get("key"));
    };
    assert_eq!(interp.span.start, 5);
    assert_eq!(interp.span.end, 34);

    let src2 = "key: $f(1, 2)\n";
    let file2 = parse_value(src2).unwrap();
    let Value::Tuple(entries2) = file2 else {
        panic!("expected a tuple");
    };
    let Some(Value::Expr(interp2)) = entries2.get("key") else {
        panic!("expected an interpolation");
    };
    assert_eq!(interp2.span.start, 5);
    assert_eq!(interp2.span.end, 13);
}

#[test]
fn string_in_value_group_holding_special_characters_is_one_string() {
    let src1 = r#"@e(key: "* _ ` #( #(id) // \"escaped\"")"#;
    let root1 = tomet_cst_parser::parse_cst(src1);
    let str_tokens1: Vec<_> = root1
        .descendants_with_tokens()
        .filter_map(|e| e.into_token())
        .filter(|t| t.kind() == tomet_cst::SyntaxKind::STRING_LITERAL)
        .map(|t| t.text().to_string())
        .collect();
    assert_eq!(str_tokens1, vec![r#""* _ ` #( #(id) // \"escaped\"""#]);

    let src2 = "@e(key: \"unterminated holding * and _\nother: 1)\n";
    let root2 = tomet_cst_parser::parse_cst(src2);
    let str_tokens2: Vec<_> = root2
        .descendants_with_tokens()
        .filter_map(|e| e.into_token())
        .filter(|t| t.kind() == tomet_cst::SyntaxKind::STRING_LITERAL)
        .map(|t| t.text().to_string())
        .collect();
    assert_eq!(str_tokens2, vec!["\"unterminated holding * and _"]);
}
