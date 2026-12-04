//! Lowering refuses a nexus -- `@name`, a `::name` declaration or connect -- that has no primary group, `(args)`
//! or `[content]`, at the offset where the nexus begins; the tree it reads is the CST's, whole.

use crate::{
    Error, lower_attribute, lower_cotomet_document, lower_cotomet_document_or_value,
    lower_cotomet_value, lower_data_document, lower_data_document_or_value, lower_document,
    lower_value,
};
use tomet_ast::{Block, Entry, Tuple, Value};
use tomet_cst_parser::{parse_cst, parse_cst_data_file, parse_cst_value};
use tomet_tree::ValueExt;

fn file(src: &str) -> Result<tomet_ast::Document, Error> {
    lower_document(&parse_cst(src))
}

fn value(src: &str) -> Result<Value, Error> {
    lower_value(&parse_cst_value(src))
}

fn refusal(result: Result<impl std::fmt::Debug, Error>, src: &str) -> Error {
    match result {
        Ok(ok) => panic!("{src:?} should be refused, got {ok:?}"),
        Err(e) => e,
    }
}

#[test]
fn a_block_nexus_without_a_primary_group_is_refused_where_it_begins() {
    for (src, at) in [
        ("@name\n", 0),
        ("@name{}\n", 0),
        ("@name#(id)\n", 0),
        ("@name{}#(id)\n", 0),
        ("@name::rule(a)\n", 0),
        ("@name::{a: 1}\n", 0),
        ("@name::(a: 1)\n", 0),
        ("a\n\n@name{}\n", 3),
        ("::name\n", 0),
        ("::name{}\n", 0),
    ] {
        let e = refusal(file(src), src);
        assert!(
            e.message.contains("needs a primary group"),
            "{src:?}: {}",
            e.message
        );
        assert_eq!(e.offset, at, "{src:?}");
    }
}

#[test]
fn a_declaration_refuses_a_connect_before_it_reads_any_group() {
    // A nameless `::(...)` would otherwise be read as the declaration's own args.
    for src in [
        "::name::(a: 1)\n",
        "::name::{a: 1}\n",
        "::name(a)::{b: 1}\n",
        "::name()::rule(a)\n",
    ] {
        let e = refusal(file(src), src);
        assert!(
            e.message.contains("takes no `::connect`"),
            "{src:?}: {}",
            e.message
        );
        assert_eq!(e.offset, 0, "{src:?}");
    }
}

#[test]
fn lower_declaration_holds_to_the_same_rule() {
    for (src, message) in [
        ("::meta{ a: 1 }\n", "needs a primary group"),
        ("::meta\n", "needs a primary group"),
        ("::meta:(a: 1)\n", "takes no `::connect`"),
    ] {
        let root = parse_cst(src);
        let node = root.children().next().expect("an attribute");
        let e = lower_attribute(&node).expect_err(src);
        assert!(e.message.contains(message), "{src:?}: {}", e.message);
    }
    let root = parse_cst("::vocabulary(ns){ a: 1 }\n");
    let decl = lower_attribute(&root.children().next().unwrap()).unwrap();
    assert!(decl.data.args.is_some() && decl.data.meta.is_some());
}

#[test]
fn a_nexus_inside_a_value_is_held_to_it_too() {
    for (src, at) in [
        ("k: @name{}\n", 3),
        ("k: @name#(id)\n", 3),
        ("k: @name::rule(a)\n", 3),
        ("k: @name::{a: 1}\n", 3),
        ("a: [ x @name{} ]\n", 7),
        ("k: (@name{})\n", 4),
    ] {
        let e = refusal(value(src), src);
        assert!(
            e.message.contains("needs a primary group"),
            "{src:?}: {}",
            e.message
        );
        assert_eq!(e.offset, at, "{src:?}");
    }
    // Bare, in a value, it is a string.
    assert_eq!(
        value("k: @name\n").unwrap(),
        Value::Tuple(Tuple::from_named(vec![(
            "k".into(),
            Value::Scalar(tomet_scalar::Scalar::Text("@name".into()))
        )]))
    );
    assert!(value("k: @name()\n").is_ok());
    assert!(value("k: @name[ x ]\n").is_ok());
}

#[test]
fn a_data_file_body_is_held_to_it_too() {
    let root = parse_cst_value("k: @name{}\n");
    let e =
        lower_data_document(&root, "k: @name{}\n").expect_err("a nexus without a primary group");
    assert!(e.message.contains("needs a primary group"), "{}", e.message);
    assert_eq!((e.line, e.column, e.offset), (1, 4, 3));
}

#[test]
fn a_named_connect_without_a_primary_group_is_refused_at_the_colon() {
    for (src, at) in [
        ("@el(a)::rule{x: 1}\n", 6),
        ("@el(a)::rule{}\n", 6),
        ("-#(id) ::rule{}\n", 7),
        ("=#(id) ::rule{}\n", 7),
        // A bracket-less body claims the connect all the same.
        ("- item ::rule{a: 1}\n", 7),
        ("= H ::rule{a: 1}\n", 4),
    ] {
        let e = refusal(file(src), src);
        assert!(
            e.message.contains("`::rule` needs a primary group"),
            "{src:?}: {}",
            e.message
        );
        assert_eq!(e.offset, at, "{src:?}");
    }
}

#[test]
fn a_nameless_connect_cannot_hold_content() {
    let e = refusal(file("@el(a)::[x]\n"), "@el(a)::[x]");
    assert!(e.message.contains("nameless"), "{}", e.message);
    assert_eq!(e.offset, 8);
}

#[test]
fn what_has_a_primary_group_lowers() {
    for src in [
        "@name()\n",
        "@name[ x ]\n",
        "@name\n| a\n",
        "@name(a)[x]{k: 1}#(id)::rule(b)\n",
        "@el(a)::{b: 1}\n",
        "@el(a)::(b: 1)\n",
        "ping @alice\n",
        "- item ::{a: 1}\n",
        "= heading {a: 1}\n",
        "- #(id)\n",
        "::kind(x)\n",
    ] {
        file(src).unwrap_or_else(|e| panic!("{src:?}: {e}"));
    }
    let doc = file("@name\n| a\n").unwrap();
    assert!(matches!(&doc.body[0], Block::Element(el) if el.content.is_some()));
}

#[test]
fn fenced_code_block_line_markers_lower_identically_to_legacy() {
    use tomet_ast::Inline;

    let marked = "```(rust)\n`` fn main() {\n``     println!();\n`` }\n```\n";
    let legacy = "```(rust)\nfn main() {\n    println!();\n}\n```\n";

    let doc_marked = file(marked).expect("parse marked");
    let doc_legacy = file(legacy).expect("parse legacy");

    // Both spellings produce the exact same text content
    let extract_raw = |doc: &tomet_ast::Document| -> String {
        match &doc.body[0] {
            Block::Element(el) => match &el.content.as_ref().unwrap()[0] {
                Block::Paragraph(p) => match &p.content[0] {
                    Inline::Raw(r) => r.value.clone(),
                    other => panic!("expected raw inline, got {other:?}"),
                },
                other => panic!("expected paragraph, got {other:?}"),
            },
            other => panic!("expected element, got {other:?}"),
        }
    };

    assert_eq!(extract_raw(&doc_marked), extract_raw(&doc_legacy));
    assert_eq!(extract_raw(&doc_marked), "fn main() {\n    println!();\n}");
}

#[test]
fn fenced_code_block_line_marker_rules() {
    use tomet_ast::Inline;

    let extract_raw = |src: &str| -> String {
        let doc = file(src).unwrap_or_else(|e| panic!("{src:?}: {e}"));
        match &doc.body[0] {
            Block::Element(el) => match &el.content.as_ref().unwrap()[0] {
                Block::Paragraph(p) => match &p.content[0] {
                    Inline::Raw(r) => r.value.clone(),
                    other => panic!("expected raw inline, got {other:?}"),
                },
                other => panic!("expected paragraph, got {other:?}"),
            },
            other => panic!("expected element, got {other:?}"),
        }
    };

    // 1. Bare `` line is an empty line, and truly empty line is also allowed
    let src1 = "```\n`` first\n``\n\n`` last\n```\n";
    assert_eq!(extract_raw(src1), "first\n\n\nlast");

    // 2. Exactly one space is stripped as separator; second space is content
    let src2 = "```\n``  two spaces\n``   three spaces\n```\n";
    assert_eq!(extract_raw(src2), " two spaces\n  three spaces");

    // 3. Content starting with `` is written `` ``
    let src3 = "```\n`` `` code\n```\n";
    assert_eq!(extract_raw(src3), "`` code");

    // 4. Marked line holding ``` does not close fence
    let src4 = "```\n`` ```\n`` code\n```\n";
    assert_eq!(extract_raw(src4), "```\ncode");

    // 5. In a | run
    let src5 = "@memo\n| ```\n| `` hello\n| ```\n";
    let doc5 = file(src5).expect("parse in pipe run");
    match &doc5.body[0] {
        Block::Element(memo) => match &memo.content.as_ref().unwrap()[0] {
            Block::Element(raw) => match &raw.content.as_ref().unwrap()[0] {
                Block::Paragraph(p) => match &p.content[0] {
                    Inline::Raw(r) => assert_eq!(r.value, "hello"),
                    other => panic!("expected raw inline, got {other:?}"),
                },
                other => panic!("expected paragraph, got {other:?}"),
            },
            other => panic!("expected raw block, got {other:?}"),
        },
        other => panic!("expected memo, got {other:?}"),
    }
}

#[test]
fn an_unnamed_entry_written_twice_is_a_clash_at_its_position() {
    for (src, message) in [
        ("@memo(1)::(2)\n", "duplicate key `0`: first written at 1:7"),
        ("@memo(1)::(1)\n", "duplicate key `0`: first written at 1:7"),
        (
            "@memo(1, 2)::(3)\n",
            "duplicate key `0`: first written at 1:7",
        ),
        (
            "@memo(a: (1))::(a: (2))\n",
            "duplicate key `a.0`: first written at 1:11",
        ),
    ] {
        let e = refusal(file(src), src);
        assert_eq!(e.message, message, "{src:?}");
    }
}

#[test]
fn unnamed_entries_merge_when_both_are_tuples_or_only_one_side_has_them() {
    let doc = file("@memo((x: 1), k: 0)::((y: 2), 3)\n").unwrap();
    let Block::Element(el) = &doc.body[0] else {
        panic!()
    };
    let args = el.data.args.as_ref().unwrap();
    assert_eq!(args.len(), 3);
    let Some(Value::Tuple(first)) = args.nth_unnamed(0) else {
        panic!("{args:?}")
    };
    assert_eq!(
        first.get("x"),
        Some(&Value::Scalar(tomet_scalar::Scalar::Int(1)))
    );
    assert_eq!(
        first.get("y"),
        Some(&Value::Scalar(tomet_scalar::Scalar::Int(2)))
    );
    assert_eq!(
        args.get("k"),
        Some(&Value::Scalar(tomet_scalar::Scalar::Int(0)))
    );
    assert_eq!(
        args.nth_unnamed(1),
        Some(&Value::Scalar(tomet_scalar::Scalar::Int(3)))
    );
    // The first writer's entries stay as written; what only the second has comes after.
    assert_eq!(args.nth(1).and_then(|e| e.name()), Some("k"));
}

#[test]
fn merge_named_entries_disjoint_and_recursive() {
    let doc = file("@memo(a: (x: 1))::(b: 2)::(a: (y: 3))\n").unwrap();
    let Block::Element(el) = &doc.body[0] else {
        panic!()
    };
    let args = el.data.args.as_ref().unwrap();
    assert_eq!(args.len(), 2);
    let a_val = args.get("a").unwrap();
    match a_val {
        Value::Tuple(t) => {
            assert_eq!(
                t.get("x"),
                Some(&Value::Scalar(tomet_scalar::Scalar::Int(1)))
            );
            assert_eq!(
                t.get("y"),
                Some(&Value::Scalar(tomet_scalar::Scalar::Int(3)))
            );
        }
        other => panic!("expected tuple, got {other:?}"),
    }
    assert_eq!(
        args.get("b"),
        Some(&Value::Scalar(tomet_scalar::Scalar::Int(2)))
    );
}

#[test]
fn a_group_that_holds_an_element_merges_its_pairs_and_keeps_every_entry() {
    let doc = file("@memo(){ a: 1, @x(1) }::{ b: 2, @y(2) }\n").unwrap();
    let Block::Element(el) = &doc.body[0] else {
        panic!()
    };
    let group = el.data.meta.as_ref().unwrap();
    let written: Vec<String> = group
        .0
        .iter()
        .map(|entry| match entry {
            tomet_ast::Entry::Pair(key, _) => key.clone(),
            tomet_ast::Entry::Element(child) => format!("@{}", child.name.name),
            tomet_ast::Entry::Hole(_) => "?".to_string(),
        })
        .collect();
    assert_eq!(written, ["a", "@x", "b", "@y"]);

    let src = "@memo(){ a: 1, @x(1) }::{ a: 2 }\n";
    let e = refusal(file(src), src);
    assert_eq!(e.message, "duplicate key `a`: first written at 1:10");
}

#[test]
fn a_key_written_twice_is_a_clash_that_names_the_first_place() {
    for (src, message) in [
        (
            "@memo(a: 1)::(a: 1)\n",
            "duplicate key `a`: first written at 1:7",
        ),
        (
            "@memo(a: 1)::(a: 2)\n",
            "duplicate key `a`: first written at 1:7",
        ),
        (
            "@memo(a: (1, 2))::(a: 1)\n",
            "duplicate key `a`: first written at 1:7",
        ),
        (
            "@memo(a: list(x))::(a: list(x))\n",
            "duplicate key `a`: first written at 1:7",
        ),
        (
            "@memo(){ a: 1 }::{ a: 2 }\n",
            "duplicate key `a`: first written at 1:10",
        ),
        (
            "@memo(){ a: 1 }::meta(a: 2)\n",
            "duplicate key `a`: first written at 1:10",
        ),
        (
            "@memo(a: (x: 1))\n::(b: 2)\n::(a: (x: 3))\n",
            "duplicate key `a.x`: first written at 1:11",
        ),
        (
            "@memo(a: 1)::(b: 2)::(b: 3)\n",
            "duplicate key `b`: first written at 1:15",
        ),
    ] {
        let e = refusal(file(src), src);
        assert_eq!(e.message, message, "{src:?}");
    }
    let src = "@memo(a: 1)\n::(b: 2)\n::(b: 3)\n";
    let e = refusal(file(src), src).located_in(src);
    assert_eq!(
        (e.line, e.column),
        (3, 4),
        "the error is at the second writer"
    );
}

#[test]
fn tuple_duplicate_keys_and_literal_constructors() {
    for (src, message) in [
        (
            "@memo(\"0\": a, b)\n",
            "a value without a name must come before the named ones",
        ),
        ("@memo(b, \"0\": a)\n", "duplicate key `0`"),
        (
            "@memo(\"0\": 1)::(2)\n",
            "duplicate key `0`: first written at 1:7",
        ),
        (
            "@memo(k: string(name: 1))\n",
            "string() takes no named fields",
        ),
        ("@memo(k: int(name: 1))\n", "int() takes no named fields"),
        (
            "@memo(k: float(name: 1))\n",
            "float() takes no named fields",
        ),
    ] {
        let e = refusal(file(src), src);
        assert_eq!(e.message, message, "{src:?}");
    }

    // (b, "2": a) is valid: unnamed before named
    let doc = file("@memo(b, \"2\": a)\n").unwrap();
    let Block::Element(el) = &doc.body[0] else {
        panic!()
    };
    let args = el.data.args.as_ref().unwrap();
    assert_eq!(args.len(), 2);
    assert_eq!(args.nth(0).unwrap().name(), None);
    assert_eq!(args.nth(1).unwrap().name(), Some("2"));

    // ("404": x, "500": y) is a tuple with two keys and nothing more
    let doc = file("@memo(\"404\": x, \"500\": y)\n").unwrap();
    let Block::Element(el) = &doc.body[0] else {
        panic!()
    };
    let args = el.data.args.as_ref().unwrap();
    assert_eq!(args.len(), 2);
    assert_eq!(
        args.get("404"),
        Some(&Value::Scalar(tomet_scalar::Scalar::Text("x".into())))
    );
    assert_eq!(
        args.get("500"),
        Some(&Value::Scalar(tomet_scalar::Scalar::Text("y".into())))
    );
}

#[test]
fn value_starting_brace_is_error_and_middle_brace_is_scalar() {
    let err = file("@memo(a: {x: 1})\n").unwrap_err();
    assert_eq!(err.message, "`{` cannot start a value: write `(k: v)`");
    assert_eq!(err.offset, 9); // offset of `{`

    // In the middle of a value, `{` is part of scalar text
    let doc = file("@memo(a: x {y})\n").unwrap();
    let Block::Element(el) = &doc.body[0] else {
        panic!()
    };
    let args = el.data.args.as_ref().unwrap();
    assert_eq!(
        args.get("a"),
        Some(&Value::Scalar(tomet_scalar::Scalar::Text("x {y}".into())))
    );
}

#[test]
fn a_dotted_declaration_head_is_namespaced() {
    for (src, namespace, name) in [
        ("::catasto.upstream(a: 1)\n", Some("catasto"), "upstream"),
        ("::std.kind(config)\n", Some("std"), "kind"),
        ("::a.b.c(x)\n", Some("a.b"), "c"),
        ("::kind(config)\n", None, "kind"),
    ] {
        let doc = file(src).expect(src);
        let head = &doc.header[0].name;
        assert_eq!(
            (head.namespace.as_deref(), head.name.as_str()),
            (namespace, name),
            "{src}"
        );
    }
}

/// `tomet_spelling::write_scalar` writes a float with no finite value as the call that makes it;
/// this is the reading it is held to.
#[test]
fn a_float_with_no_finite_value_is_read_from_the_call_that_writes_it() {
    use tomet_scalar::Scalar;
    for (src, holds) in [
        ("float(nan)", f64::is_nan as fn(f64) -> bool),
        ("float(inf)", |f| f == f64::INFINITY),
        ("float(-inf)", |f| f == f64::NEG_INFINITY),
    ] {
        let Value::Scalar(Scalar::Float(f)) = value(src).unwrap() else {
            panic!("`{src}` is not a float");
        };
        assert!(holds(f), "`{src}` read as {f}");
    }
}

#[test]
fn positions_only_on_the_left_for_all_four_paren_kinds() {
    const WANT_ERR: &str = "a value without a name must come before the named ones";

    // 1. Value tuple
    for valid in [
        "(a, b, k: v)",
        "(1: a, 2: b)",
        "(\"1\": a, \"2\": b)",
        "(a, b)",
    ] {
        assert!(value(valid).is_ok(), "{valid}");
    }
    for invalid in [
        "(a, k: v, b)",
        "(\"1\": a, b)",
        "(\"0\": a, b)",
        "(1: a, b)",
    ] {
        let err = value(invalid).unwrap_err();
        assert_eq!(err.message, WANT_ERR, "{invalid}");
    }

    // 2. Call args
    for valid in [
        "@c(x: glyph(triangle, pkg: lucide))\n",
        "@c(x: glyph(1: a, 2: b))\n",
    ] {
        assert!(file(valid).is_ok(), "{valid}");
    }
    for invalid in [
        "@c(x: glyph(pkg: lucide, triangle))\n",
        "@c(x: glyph(\"1\": a, b))\n",
    ] {
        let err = file(invalid).unwrap_err();
        assert_eq!(err.message, WANT_ERR, "{invalid}");
    }

    // 3. Element args
    for valid in ["@card(a, k: v)\n", "@card(1: a, 2: b)\n", "@card(a, b)\n"] {
        assert!(file(valid).is_ok(), "{valid}");
    }
    for invalid in [
        "@card(k: v, a)\n",
        "@card(\"1\": a, b)\n",
        "@card(1: a, b)\n",
    ] {
        let err = file(invalid).unwrap_err();
        assert_eq!(err.message, WANT_ERR, "{invalid}");
    }

    // 4. Declaration args
    for valid in ["::use(a, k: v)\n", "::decl(1: a, 2: b)\n", "::use(a, b)\n"] {
        assert!(file(valid).is_ok(), "{valid}");
    }
    for invalid in [
        "::use(k: v, a)\n",
        "::decl(\"1\": a, b)\n",
        "::decl(1: a, b)\n",
    ] {
        let err = file(invalid).unwrap_err();
        assert_eq!(err.message, WANT_ERR, "{invalid}");
    }
}

#[test]
fn cotomet_scopes_and_dotted_keys_lower_to_equivalent_nested_tuples() {
    use tomet_scalar::Scalar;

    let a = value("ui.markers.enable: true\n").unwrap();
    let b = value("ui.markers { enable: true }\n").unwrap();
    let c = value("ui { markers { enable: true } }\n").unwrap();
    assert_eq!(a, b);
    assert_eq!(b, c);
    assert_eq!(
        a,
        Value::Tuple(Tuple::from_named([(
            "ui".to_string(),
            Value::Tuple(Tuple::from_named([(
                "markers".to_string(),
                Value::Tuple(Tuple::from_named([(
                    "enable".to_string(),
                    Value::Scalar(Scalar::Bool(true)),
                )]))
            )]))
        )]))
    );

    let root = parse_cst_value("ui.markers.enable: true\n");
    assert_eq!(
        lower_data_document(&root, "ui.markers.enable: true\n")
            .unwrap()
            .body,
        a
    );
}

#[test]
fn quoted_keys_and_float_keys_are_never_split_on_dot() {
    use tomet_scalar::Scalar;

    let v = value("\"a.tmt\": 1\n\"a.b\" { c: 2 }\n1.0: 3\n").unwrap();
    let Value::Tuple(top) = v else {
        panic!("expected tuple");
    };
    assert_eq!(top.get("a.tmt"), Some(&Value::Scalar(Scalar::Int(1))));
    let Some(Value::Tuple(ab)) = top.get("a.b") else {
        panic!("expected quoted scope tuple");
    };
    assert_eq!(ab.get("c"), Some(&Value::Scalar(Scalar::Int(2))));
    assert_eq!(top.get("1.0"), Some(&Value::Scalar(Scalar::Int(3))));
}

#[test]
fn cotomet_empty_comment_only_and_merged_scopes() {
    use tomet_scalar::Scalar;

    let empty = value("book {}\nnotes {\n  // only a comment\n}\n").unwrap();
    let Value::Tuple(top) = empty else {
        panic!("expected tuple");
    };
    assert_eq!(top.get("book"), Some(&Value::Tuple(Tuple::new())));
    assert_eq!(top.get("notes"), Some(&Value::Tuple(Tuple::new())));

    let merged = value(
        "ui.markers { enable: true }\nbook { title: \"a\" }\nui.hero_chips: (status)\nbook { lang: en }\n",
    )
    .unwrap();
    let Value::Tuple(top) = merged else {
        panic!("expected tuple");
    };
    let keys: Vec<&str> = top.named().map(|(k, _)| k).collect();
    assert_eq!(keys, ["ui", "book"]);

    let Some(Value::Tuple(ui)) = top.get("ui") else {
        panic!("expected ui tuple");
    };
    let Some(Value::Tuple(markers)) = ui.get("markers") else {
        panic!("expected markers tuple");
    };
    assert_eq!(
        markers.get("enable"),
        Some(&Value::Scalar(Scalar::Bool(true)))
    );
    assert_eq!(
        ui.get("hero_chips"),
        Some(&Value::Tuple(Tuple::from_unnamed([Value::Scalar(
            Scalar::Text("status".into())
        )])))
    );

    let Some(Value::Tuple(book)) = top.get("book") else {
        panic!("expected book tuple");
    };
    assert_eq!(
        book.get("title"),
        Some(&Value::Scalar(Scalar::Text("a".into())))
    );
    assert_eq!(
        book.get("lang"),
        Some(&Value::Scalar(Scalar::Text("en".into())))
    );

    // Empty scope + non-empty scope merges cleanly.
    let re_opened = value("book {}\nbook { title: \"a\" }\nbook {}\n").unwrap();
    let Value::Tuple(re_top) = re_opened else {
        panic!("expected tuple");
    };
    let Some(Value::Tuple(re_book)) = re_top.get("book") else {
        panic!("expected book tuple");
    };
    assert_eq!(
        re_book.get("title"),
        Some(&Value::Scalar(Scalar::Text("a".into())))
    );
}

#[test]
fn cotomet_duplicate_leaf_and_value_vs_scope_conflicts_report_exact_offsets() {
    for (src, msg_part, expected_offset) in [
        (
            "book { title: \"a\" }\nbook.title: \"b\"\n",
            "duplicate key `book.title`",
            20,
        ),
        (
            "book { title: \"a\" }\nbook { title: \"b\" }\n",
            "duplicate key `book.title`",
            27,
        ),
        (
            "ui.markers.enable: true\nui.markers.enable: false\n",
            "duplicate key `ui.markers.enable`",
            24,
        ),
        (
            "book: \"foo\"\nbook { title: \"a\" }\n",
            "cannot open `book` as a scope",
            12,
        ),
        (
            "book { title: \"a\" }\nbook: \"foo\"\n",
            "cannot bind `book` as a value",
            20,
        ),
        ("a.b: 1\na.b.c: 2\n", "cannot open `a.b` as a scope", 7),
        ("a.b.c: 2\na.b: 1\n", "cannot bind `a.b` as a value", 9),
        (
            "book: (title: \"a\")\nbook { lang: en }\n",
            "cannot open `book` as a scope",
            19,
        ),
    ] {
        let root = parse_cst_value(src);
        let err = lower_data_document(&root, src).expect_err(src);
        assert!(
            err.message.contains(msg_part),
            "{src:?}: got {:?}",
            err.message
        );
        assert_eq!(err.offset, expected_offset, "{src:?}: {err:?}");
        let expected_at = tomet_position::LineIndex::new(src).line_col(expected_offset);
        assert_eq!(
            (err.line, err.column),
            (expected_at.line, expected_at.column),
            "{src:?}: {err:?}"
        );
    }
}

#[test]
fn cotomet_rejects_invalid_braces_unclosed_scopes_and_bare_values_in_scope() {
    for (src, msg_part) in [
        ("book: { title: \"a\" }\n", "`{` cannot start a value"),
        ("custom: ({ a: 1 })\n", "`{` cannot start a value"),
        ("custom: (k: { a: 1 })\n", "`{` cannot start a value"),
        ("call({ a: 1 })\n", "`{` cannot start a value"),
        ("icon({ color: \"#f97316\" })\n", "`{` cannot start a value"),
        ("book: { title: \"a\" } extra\n", "`{` cannot start a value"),
        ("a: ({ c: 1 } extra)\n", "`{` cannot start a value"),
        (
            "custom: (book { a: 1 }, 2)\n",
            "a value without a name must come before the named ones",
        ),
        (
            "call(book { a: 1 }, 2)\n",
            "a value without a name must come before the named ones",
        ),
        (
            "custom: (a: 1, b { c: 1 }, 2)\n",
            "a value without a name must come before the named ones",
        ),
        ("book {\n  title: \"a\"\n", "unterminated '{', expected '}'"),
        (
            "custom: (book {\n  title: \"a\"\n",
            "unterminated '{', expected '}'",
        ),
        ("custom: (book {\n  title: \"a\"\n)\n", "expected"),
        ("book {\n  stray\n}\n", "expected 'key: value' entry"),
        (
            "book { a: 1 } other { b: 2 }\n",
            "expected ',' or a newline",
        ),
        (
            "book { a: \"1\" b: 2 }\n",
            "expected ',' or a newline between entries",
        ),
        (
            "book { a: (1) b: 2 }\n",
            "expected ',' or a newline between entries",
        ),
    ] {
        let root = parse_cst_value(src);
        let err = lower_data_document(&root, src).expect_err(src);
        assert!(
            err.message.contains(msg_part),
            "{src:?}: got {:?}",
            err.message
        );
        let err_val = lower_value(&root).expect_err(src);
        assert!(
            err_val.message.contains(msg_part),
            "{src:?} (lower_value): got {:?}",
            err_val.message
        );
    }

    let decl_anon = "::constructor({ a: 1 })\n";
    let decl_err =
        lower_data_document(&parse_cst_data_file(decl_anon), decl_anon).expect_err(decl_anon);
    assert!(
        decl_err.message.contains("`{` cannot start a value"),
        "{decl_anon:?}: got {:?}",
        decl_err.message
    );
}

#[test]
fn single_pass_data_file_preserves_exact_spans_past_header_declarations() {
    let src = "::kind(blueprint)\nbook {\n  expr: $(var.x)\n  seat: <$int>\n  <$string>: 1\n}\n";
    let root = parse_cst_data_file(src);
    let file = lower_data_document(&root, src).unwrap();
    assert_eq!(file.header.len(), 1);

    let Value::Tuple(top) = &file.body else {
        panic!("expected tuple");
    };
    let body_start = src.find("book").unwrap();
    assert!(
        top.span()
            .unwrap()
            .exact_eq(&tomet_span::Span::new(body_start, src.len() - 1))
    );
    let Some(Value::Tuple(book)) = top.get("book") else {
        panic!("expected book tuple");
    };
    let brace_start = src.find('{').unwrap();
    assert!(
        book.span()
            .unwrap()
            .exact_eq(&tomet_span::Span::new(brace_start, src.len() - 1))
    );
    let Some(Value::Expr(interp)) = book.get("expr") else {
        panic!("expected interp");
    };
    let expr_start = src.find("$(var.x)").unwrap();
    assert_eq!(interp.span.start, expr_start);
    assert_eq!(interp.expr.span.start, expr_start + 2);

    let Some(Value::TypeSlot(seat)) = book.get("seat") else {
        panic!("expected type seat");
    };
    let seat_start = src.find("<$int>").unwrap();
    assert_eq!(seat.span.start, seat_start);
    assert_eq!(seat.expr.span.start, seat_start + 2);

    let key_seat = book
        .entries()
        .find_map(|e| e.type_slot_key())
        .expect("type seat key");
    let key_start = src.find("<$string>").unwrap();
    assert_eq!(key_seat.span.start, key_start);
    assert_eq!(key_seat.expr.span.start, key_start + 2);
}

#[test]
fn cotomet_lowering_rejects_all_four_non_data_constructs_with_exact_offsets() {
    for (src, msg_part, expected_offset) in [
        ("a: $(var.x)\n", "an expression", 3),
        ("a: {$ 1 + 2 }\n", "an expression", 3),
        ("a: $f(1)\n", "an expression", 3),
        ("a: <$int>\n", "a type slot", 3),
        ("<$string>: 1\n", "a type slot", 0),
        ("a: <?matcher>\n", "a hole", 3),
        ("a: <?>\n", "a hole", 3),
        ("a: <?m>[hi]\n", "a hole", 3),
        ("a: [hello]\n", "block content", 3),
        ("a: []\n", "block content", 3),
        ("a: | pipe\n", "block content", 3),
        ("::meta(a: <$int>)\n", "a type slot", 10),
        ("::meta(a: <?m>)\n", "a hole", 10),
        ("::meta(a: [])\n", "block content", 10),
        ("::meta() { k: <?m> }\n", "a hole", 14),
        ("a: @e() { k: <?m> }\n", "a hole", 13),
        ("::meta(a: $(x))\n", "an attribute takes no expression", 10),
    ] {
        let root = parse_cst_data_file(src);
        let err = lower_cotomet_document(&root, src).expect_err(src);
        assert!(
            err.message.contains(msg_part),
            "{src:?}: got {:?}",
            err.message
        );
        assert_eq!(err.offset, expected_offset, "{src:?}: {err:?}");
    }

    for (src, msg_part, expected_offset) in [
        ("$(var.x)", "an expression", 0),
        ("<$int>", "a type slot", 0),
        ("<?m>", "a hole", 0),
        ("[]", "block content", 0),
        ("(<$string>: 1)", "a type slot", 1),
    ] {
        let root = parse_cst_value(src);
        let err = lower_cotomet_value(&root).expect_err(src);
        assert!(
            err.message.contains(msg_part),
            "{src:?}: got {:?}",
            err.message
        );
        assert_eq!(err.offset, expected_offset, "{src:?}: {err:?}");
    }
}

#[test]
fn lower_file_or_value_handles_headers_and_lone_values() {
    let f1 =
        lower_cotomet_document_or_value(&parse_cst_data_file("::kind(x)\n42\n"), "::kind(x)\n42\n")
            .unwrap();
    assert_eq!(f1.header.len(), 1);
    assert_eq!(f1.body.as_i64(), Some(42));

    let f2 = lower_data_document_or_value(
        &parse_cst_data_file("::kind(x)\nBlur(5)\n"),
        "::kind(x)\nBlur(5)\n",
    )
    .unwrap();
    assert_eq!(f2.header.len(), 1);
    assert!(matches!(f2.body, Value::Constructor(ref n, _) if n == "Blur"));

    let err = lower_cotomet_document_or_value(
        &parse_cst_data_file("a: 1\n::kind(x)\n"),
        "a: 1\n::kind(x)\n",
    )
    .unwrap_err();
    assert!(err.message.contains("top of the document"), "{err}");
}

#[test]
fn tmt_markup_expands_bare_dotted_keys_and_keeps_quoted_and_numeric_flat() {
    use tomet_scalar::Scalar;

    let doc = file(
        "::field(url.wiki: (type: list), 1.0: 2, true: 3)\n\
         @memo(a.b: 1, \"a.b\": 2, 1.0: 3, true.a: 4){ c.d: 5, \"c.d\": 6, 1.0: 7, true: 8 }\n",
    )
    .unwrap();
    let decl_args = doc.header[0].data.args.as_ref().unwrap();
    assert!(!decl_args.contains_key("url.wiki"));
    assert_eq!(
        decl_args
            .get("url")
            .unwrap()
            .as_tuple()
            .unwrap()
            .get("wiki")
            .unwrap()
            .as_tuple()
            .unwrap()
            .get("type"),
        Some(&Value::Scalar(Scalar::Text("list".into())))
    );
    assert_eq!(decl_args.get("1.0"), Some(&Value::Scalar(Scalar::Int(2))));
    assert_eq!(decl_args.get("true"), Some(&Value::Scalar(Scalar::Int(3))));

    let Block::Element(el) = &doc.body[0] else {
        panic!("expected element");
    };
    let args = el.data.args.as_ref().unwrap();
    assert_eq!(
        args.get("a").unwrap().as_tuple().unwrap().get("b"),
        Some(&Value::Scalar(Scalar::Int(1)))
    );
    assert_eq!(args.get("a.b"), Some(&Value::Scalar(Scalar::Int(2))));
    assert_eq!(args.get("1.0"), Some(&Value::Scalar(Scalar::Int(3))));
    assert_eq!(
        args.get("true").unwrap().as_tuple().unwrap().get("a"),
        Some(&Value::Scalar(Scalar::Int(4)))
    );

    let group = el.data.meta.as_ref().unwrap();
    assert_eq!(
        group.get("c").unwrap().as_tuple().unwrap().get("d"),
        Some(&Value::Scalar(Scalar::Int(5)))
    );
    assert_eq!(group.get("c.d"), Some(&Value::Scalar(Scalar::Int(6))));
    assert_eq!(group.get("1.0"), Some(&Value::Scalar(Scalar::Int(7))));
    assert_eq!(group.get("true"), Some(&Value::Scalar(Scalar::Int(8))));
}

#[test]
fn scopes_work_inside_tuples_calls_declarations_and_value_groups() {
    let ctmt_src = "\
::constructor(git { args.url { type: string } })
custom: (
  b { c: 1 }
  d.e { f.g: 2 }
  \"h.i\" { j: 3 }
)
merged: (
  a.b { x: 1 }
  a { y: 2 }
)
pos_first: (1, b { c: 1 })
invoked: call(1, b { c: 2 }, d { e: 3 })
";
    let root = parse_cst_data_file(ctmt_src);
    let df = lower_data_document(&root, ctmt_src).unwrap();
    assert_eq!(df.header.len(), 1);
    let ctor_args = df.header[0].data.args.as_ref().unwrap();
    let git = ctor_args.get("git").unwrap().as_tuple().unwrap();
    let args = git.get("args").unwrap().as_tuple().unwrap();
    let url = args.get("url").unwrap().as_tuple().unwrap();
    assert_eq!(
        url.get("type")
            .and_then(|v| v.as_scalar())
            .and_then(|s| s.text()),
        Some(std::borrow::Cow::Borrowed("string"))
    );

    let top = df.body.as_tuple().unwrap();
    let custom = top.get("custom").unwrap().as_tuple().unwrap();
    assert_eq!(
        custom
            .get("b")
            .unwrap()
            .as_tuple()
            .unwrap()
            .get("c")
            .unwrap()
            .as_i64(),
        Some(1)
    );
    assert_eq!(
        custom
            .get("d")
            .unwrap()
            .as_tuple()
            .unwrap()
            .get("e")
            .unwrap()
            .as_tuple()
            .unwrap()
            .get("f")
            .unwrap()
            .as_tuple()
            .unwrap()
            .get("g")
            .unwrap()
            .as_i64(),
        Some(2)
    );
    assert_eq!(
        custom
            .get("h.i")
            .unwrap()
            .as_tuple()
            .unwrap()
            .get("j")
            .unwrap()
            .as_i64(),
        Some(3)
    );

    let merged = top.get("merged").unwrap().as_tuple().unwrap();
    let a = merged.get("a").unwrap().as_tuple().unwrap();
    assert_eq!(
        a.get("b")
            .unwrap()
            .as_tuple()
            .unwrap()
            .get("x")
            .unwrap()
            .as_i64(),
        Some(1)
    );
    assert_eq!(a.get("y").unwrap().as_i64(), Some(2));

    let pos_first = top.get("pos_first").unwrap().as_tuple().unwrap();
    assert_eq!(pos_first.nth_unnamed(0).unwrap().as_i64(), Some(1));
    assert_eq!(
        pos_first
            .get("b")
            .unwrap()
            .as_tuple()
            .unwrap()
            .get("c")
            .unwrap()
            .as_i64(),
        Some(1)
    );

    let Value::Constructor(call_name, call_args) = top.get("invoked").unwrap() else {
        panic!("expected call");
    };
    assert_eq!(call_name, "call");
    assert_eq!(call_args.nth_unnamed(0).unwrap().as_i64(), Some(1));
    assert_eq!(
        call_args
            .get("b")
            .unwrap()
            .as_tuple()
            .unwrap()
            .get("c")
            .unwrap()
            .as_i64(),
        Some(2)
    );

    let tmt_src = "\
::constructor(git { args.url { type: string, url.wiki: \"https://example.com\" } })

==[ Heading ]{ ui { theme: dark } }

=== Short { ui.colors { bg: black, text.primary: white } }

- item { ui { theme: dark } }
- Note { foo { bar } }

@card(a.b { x: 1, y.z: 2 }){
  ui { a: 1 }
  @em[mid]
  ui { b: 2 }
  \"x.y\" { nested.k: 3 }
  \"0\" { flag: true }
}
";
    let doc = file(tmt_src).unwrap();
    let decl_args = doc.header[0].data.args.as_ref().unwrap();
    let decl_url = decl_args
        .get("git")
        .unwrap()
        .as_tuple()
        .unwrap()
        .get("args")
        .unwrap()
        .as_tuple()
        .unwrap()
        .get("url")
        .unwrap()
        .as_tuple()
        .unwrap();
    assert_eq!(
        decl_url
            .get("url")
            .unwrap()
            .as_tuple()
            .unwrap()
            .get("wiki")
            .unwrap()
            .as_scalar()
            .unwrap()
            .text()
            .as_deref(),
        Some("https://example.com")
    );

    let Block::Section(sec) = &doc.body[0] else {
        panic!("expected section");
    };
    assert_eq!(
        sec.data
            .meta
            .as_ref()
            .unwrap()
            .get("ui")
            .unwrap()
            .as_tuple()
            .unwrap()
            .get("theme")
            .unwrap()
            .as_scalar()
            .unwrap()
            .text()
            .as_deref(),
        Some("dark")
    );
    let Block::Section(short_sec) = &sec.blocks[0] else {
        panic!("expected subsection");
    };
    let colors = short_sec
        .data
        .meta
        .as_ref()
        .unwrap()
        .get("ui")
        .unwrap()
        .as_tuple()
        .unwrap()
        .get("colors")
        .unwrap()
        .as_tuple()
        .unwrap();
    assert_eq!(
        colors
            .get("text")
            .unwrap()
            .as_tuple()
            .unwrap()
            .get("primary")
            .unwrap()
            .as_scalar()
            .unwrap()
            .text()
            .as_deref(),
        Some("white")
    );

    let Block::List(list) = &short_sec.blocks[0] else {
        panic!("expected list");
    };
    assert_eq!(list.items.len(), 2);
    let item0_val = list.items[0]
        .data
        .meta
        .as_ref()
        .unwrap_or_else(|| panic!("expected data value on item[0]: {:?}", list.items[0]));
    let item_ui = item0_val.get("ui").unwrap().as_tuple().unwrap();
    assert_eq!(
        item_ui
            .get("theme")
            .unwrap()
            .as_scalar()
            .unwrap()
            .text()
            .as_deref(),
        Some("dark")
    );
    assert!(
        list.items[1].data.meta.is_none(),
        "prose braces degrade cleanly"
    );

    let Block::Element(card) = &short_sec.blocks[1] else {
        panic!("expected card element");
    };
    let card_args = card.data.args.as_ref().unwrap();
    let card_b = card_args
        .get("a")
        .unwrap()
        .as_tuple()
        .unwrap()
        .get("b")
        .unwrap()
        .as_tuple()
        .unwrap();
    assert_eq!(
        card_b
            .get("y")
            .unwrap()
            .as_tuple()
            .unwrap()
            .get("z")
            .unwrap()
            .as_i64(),
        Some(2)
    );

    let card_group = card.data.meta.as_ref().unwrap();
    assert!(matches!(
        card_group.0.as_slice(),
        [
            Entry::Pair(ui_k, Value::Tuple(_)),
            Entry::Element(_),
            Entry::Pair(xy_k, Value::Tuple(_)),
            Entry::Pair(zero_k, Value::Tuple(_))
        ] if ui_k == "ui" && xy_k == "x.y" && zero_k == "0"
    ));
    let ui_merged = card_group.get("ui").unwrap().as_tuple().unwrap();
    assert_eq!(ui_merged.get("a").unwrap().as_i64(), Some(1));
    assert_eq!(ui_merged.get("b").unwrap().as_i64(), Some(2));
    let zero_tuple = card_group.get("0").unwrap().as_tuple().unwrap();
    assert_eq!(zero_tuple.get("flag").unwrap().as_bool(), Some(true));
}

#[test]
fn scopes_in_tmt_groups_and_connects_validate_conflicts_and_merges() {
    for (src, msg_part) in [
        (
            "@card(){ ui: 1, ui { a: 2 } }\n",
            "cannot open `ui` as a scope",
        ),
        (
            "@card(){ ui { a: 1 }, ui: 2 }\n",
            "cannot bind `ui` as a value",
        ),
        ("@card(){ ui { a: 1 }, ui { a: 2 } }\n", "duplicate key"),
        ("@card(){ ui { a: 1 } b: 2 }\n", "expected ',' or a newline"),
        ("==[ H ]{ ui { stray } }\n", "expected 'key: value' entry"),
        ("==[ H ]{ ui { a: 1 }\n", "unterminated '{', expected '}'"),
        (
            "@card(x: 1)::(git { args.url { type: string } })::(git { args.url { type: int } })\n",
            "duplicate key `git.args.url.type`: first written at 1:",
        ),
        (
            "@card()[hi]::meta(a { x: 1 })::{ a { x: 2 } }\n",
            "duplicate key `a.x`: first written at 1:",
        ),
    ] {
        let err = file(src).expect_err(src);
        assert!(err.message.contains(msg_part), "{src:?}: got {err:?}");
    }

    let ok = file("@card(x: 1)::(a { x: 1 })::{ ui { a: 1 } }::{ ui { b: 2 } }\n").unwrap();
    let Block::Element(el) = &ok.body[0] else {
        panic!("expected element");
    };
    assert_eq!(
        el.data
            .args
            .as_ref()
            .unwrap()
            .get("a")
            .unwrap()
            .as_tuple()
            .unwrap()
            .get("x")
            .unwrap()
            .as_i64(),
        Some(1)
    );
    let ui = el
        .data
        .meta
        .as_ref()
        .unwrap()
        .get("ui")
        .unwrap()
        .as_tuple()
        .unwrap();
    assert_eq!(ui.get("a").unwrap().as_i64(), Some(1));
    assert_eq!(ui.get("b").unwrap().as_i64(), Some(2));

    // Nested element inside `{...}`, interpolation gates, and quoted vs dotted keys in `::decl`.
    let nested_el = file("@elem(){ @child(){ ui { a: 1 } } }\n").unwrap();
    let Block::Element(outer) = &nested_el.body[0] else {
        panic!("expected outer element");
    };
    let Entry::Element(child) = &outer.data.meta.as_ref().unwrap().0[0] else {
        panic!("expected embedded child element");
    };
    assert_eq!(
        child
            .data
            .meta
            .as_ref()
            .unwrap()
            .get("ui")
            .unwrap()
            .as_tuple()
            .unwrap()
            .get("a")
            .unwrap()
            .as_i64(),
        Some(1)
    );

    assert!(file("@elem({$ x }){ a: {$ y } }\n").is_ok());
    let gate_after_ident = file("@elem(a {$ x })\n").unwrap();
    let Block::Element(gate_el) = &gate_after_ident.body[0] else {
        panic!("expected element");
    };
    assert_eq!(
        gate_el
            .data
            .args
            .as_ref()
            .unwrap()
            .nth_unnamed(0)
            .and_then(|v| v.as_scalar())
            .and_then(|s| s.text())
            .as_deref(),
        Some("a {$ x }")
    );
    assert!(file("@elem(){ a {$ x } }\n").is_err());

    let decl_quoted = file("::decl(a { x: 1 }, \"a.x\": 2)\n").unwrap();
    let decl_args = decl_quoted.header[0].data.args.as_ref().unwrap();
    assert_eq!(
        decl_args
            .get("a")
            .unwrap()
            .as_tuple()
            .unwrap()
            .get("x")
            .unwrap()
            .as_i64(),
        Some(1)
    );
    assert_eq!(decl_args.get("a.x").unwrap().as_i64(), Some(2));

    let decl_clash = file("::decl(a { x: 1 }, a.x: 2)\n").unwrap_err();
    assert!(
        decl_clash.message.contains("duplicate key `a.x`"),
        "{decl_clash:?}"
    );

    for (paren_conflict, msg) in [
        ("p: (a: 1, a { x: 1 })\n", "cannot open `a` as a scope"),
        ("p: (a { x: 1 }, a: 2)\n", "cannot bind `a` as a value"),
        ("p: (a { x: 1 }, a { x: 2 })\n", "duplicate key `a.x`"),
        (
            "p: call(a.b: 1, a.b { x: 2 })\n",
            "cannot open `a.b` as a scope",
        ),
    ] {
        let err = lower_data_document(&parse_cst_data_file(paren_conflict), paren_conflict)
            .expect_err(paren_conflict);
        assert!(err.message.contains(msg), "{paren_conflict:?}: {err:?}");
    }
}

#[test]
fn value_groups_expand_and_deduplicate_dotted_keys_like_scopes() {
    let doc = file(
        "@card(){ a.b: 1, @em[mid], a.c: 2, a { d: 3 }, \"a.b\": 4, 1.0: 5, true: 6 }\n\
         ==[ H ]{ ui.theme: dark, ui.colors.bg: black }\n\
         - item { meta.tag: ok, meta.rank: 1 }\n",
    )
    .unwrap();

    let Block::Element(card) = &doc.body[0] else {
        panic!("expected element");
    };
    let group = card.data.meta.as_ref().unwrap();
    let slot_names: Vec<String> = group
        .0
        .iter()
        .map(|entry| match entry {
            Entry::Pair(k, _) => k.clone(),
            Entry::Element(el) => format!("@{}", el.name.name),
            Entry::Hole(_) => "?".to_string(),
        })
        .collect();
    assert_eq!(slot_names, ["a", "@em", "a.b", "1.0", "true"]);

    let a = group.get("a").unwrap().as_tuple().unwrap();
    assert_eq!(a.get("b").unwrap().as_i64(), Some(1));
    assert_eq!(a.get("c").unwrap().as_i64(), Some(2));
    assert_eq!(a.get("d").unwrap().as_i64(), Some(3));
    assert_eq!(group.get("a.b").unwrap().as_i64(), Some(4));
    assert_eq!(group.get("1.0").unwrap().as_i64(), Some(5));
    assert_eq!(group.get("true").unwrap().as_i64(), Some(6));

    let Block::Section(sec) = &doc.body[1] else {
        panic!("expected section");
    };
    let ui = sec
        .data
        .meta
        .as_ref()
        .unwrap()
        .get("ui")
        .unwrap()
        .as_tuple()
        .unwrap();
    assert_eq!(
        ui.get("theme")
            .unwrap()
            .as_scalar()
            .unwrap()
            .text()
            .as_deref(),
        Some("dark")
    );
    assert_eq!(
        ui.get("colors")
            .unwrap()
            .as_tuple()
            .unwrap()
            .get("bg")
            .unwrap()
            .as_scalar()
            .unwrap()
            .text()
            .as_deref(),
        Some("black")
    );

    let Block::List(list) = &sec.blocks[0] else {
        panic!("expected list");
    };
    let item_meta = list.items[0]
        .data
        .meta
        .as_ref()
        .unwrap()
        .get("meta")
        .unwrap()
        .as_tuple()
        .unwrap();
    assert_eq!(
        item_meta
            .get("tag")
            .unwrap()
            .as_scalar()
            .unwrap()
            .text()
            .as_deref(),
        Some("ok")
    );
    assert_eq!(item_meta.get("rank").unwrap().as_i64(), Some(1));
}

#[test]
fn parent_child_collisions_fail_across_tmt_and_ctmt_contexts() {
    let tmt_cases = [
        ("::decl(a.b: 1, a: 2)\n", "cannot bind `a` as a value"),
        ("::decl(a: 1, a.b: 2)\n", "cannot open `a` as a scope"),
        ("::decl(a.b: 1, a.b.c: 2)\n", "cannot open `a.b` as a scope"),
        ("::decl(a.b.c: 2, a.b: 1)\n", "cannot bind `a.b` as a value"),
        ("::decl(a: (b: 1), a.b: 2)\n", "cannot open `a` as a scope"),
        ("@el(a.b: 1, a: 2)\n", "cannot bind `a` as a value"),
        ("@el(a: 1, a.b: 2)\n", "cannot open `a` as a scope"),
        ("@el(a { b: 1 }, a.b: 2)\n", "duplicate key `a.b`"),
        ("@el(a.b: 1, a { b: 2 })\n", "duplicate key `a.b`"),
        ("@el(){ a.b: 1, a: 2 }\n", "cannot bind `a` as a value"),
        ("@el(){ a: 1, a.b: 2 }\n", "cannot open `a` as a scope"),
        (
            "@el(){ a.b: 1, a.b.c: 2 }\n",
            "cannot open `a.b` as a scope",
        ),
        (
            "@el(){ a.b.c: 2, a.b: 1 }\n",
            "cannot bind `a.b` as a value",
        ),
        ("@el(){ a { b: 1 }, a.b: 2 }\n", "duplicate key `a.b`"),
        ("@el(){ a.b: 1, a { b: 2 } }\n", "duplicate key `a.b`"),
        ("@el(){ a: (b: 1), a.b: 2 }\n", "cannot open `a` as a scope"),
        (
            "@el(){ true: 1, true.a: 2 }\n",
            "cannot open `true` as a scope",
        ),
        (
            "@el(){ true.a: 1, true: 2 }\n",
            "cannot bind `true` as a value",
        ),
        ("@el(x: (a.b: 1, a: 2))\n", "cannot bind `a` as a value"),
        ("@el(x: call(a: 1, a.b: 2))\n", "cannot open `a` as a scope"),
    ];
    for (src, msg_part) in tmt_cases {
        let err = file(src).expect_err(src);
        assert!(err.message.contains(msg_part), "{src:?}: got {err:?}");
    }

    let ctmt_cases = [
        ("a.b: 1\na: 2\n", "cannot bind `a` as a value"),
        ("a: 1\na.b: 2\n", "cannot open `a` as a scope"),
        ("true: 1\ntrue.a: 2\n", "cannot open `true` as a scope"),
        ("true.a: 1\ntrue: 2\n", "cannot bind `true` as a value"),
        ("p: (a.b: 1, a: 2)\n", "cannot bind `a` as a value"),
        ("p: call(a: 1, a.b: 2)\n", "cannot open `a` as a scope"),
    ];
    for (src, msg_part) in ctmt_cases {
        let root = parse_cst_data_file(src);
        let err = lower_data_document(&root, src).expect_err(src);
        assert!(err.message.contains(msg_part), "{src:?}: got {err:?}");
    }
}

#[test]
fn connect_merges_and_clashes_handle_dotted_keys_and_prefix_depths() {
    // Disjoint dotted merges across `(args)` and `{value}` and `::meta`.
    let merged = file("@memo(a.b: 1, \"a.b\": 2)::(a.c: 3)::{\"a.d\": 4}::meta(a.d: 5)\n").unwrap();
    let Block::Element(el) = &merged.body[0] else {
        panic!("expected element");
    };
    let args = el.data.args.as_ref().unwrap();
    assert_eq!(args.get("a.b").unwrap().as_i64(), Some(2));
    let args_a = args.get("a").unwrap().as_tuple().unwrap();
    assert_eq!(args_a.get("b").unwrap().as_i64(), Some(1));
    assert_eq!(args_a.get("c").unwrap().as_i64(), Some(3));

    let val = el.data.meta.as_ref().unwrap();
    assert_eq!(val.get("a.d").unwrap().as_i64(), Some(4));
    assert_eq!(
        val.get("a")
            .unwrap()
            .as_tuple()
            .unwrap()
            .get("d")
            .unwrap()
            .as_i64(),
        Some(5)
    );

    // Clashes report `first written at line:col` and point to the second writer.
    for (src, message, second_col) in [
        (
            "@memo(a.b: 1)::(a.b: 2)\n",
            "duplicate key `a.b`: first written at 1:7",
            17,
        ),
        (
            "@memo(){ a.b: 1 }::{ a.b: 2 }\n",
            "duplicate key `a.b`: first written at 1:10",
            22,
        ),
        (
            "@memo(){ a.b: 1 }::meta(a.b: 2)\n",
            "duplicate key `a.b`: first written at 1:10",
            25,
        ),
        (
            "@memo(a.b: 1)::(a: 2)\n",
            "duplicate key `a`: first written at 1:7",
            17,
        ),
        (
            "@memo(a: 1)::(a.b: 2)\n",
            "duplicate key `a`: first written at 1:7",
            15,
        ),
        (
            "@memo(a.b { c: 1 })::(a: 2)\n",
            "duplicate key `a`: first written at 1:7",
            23,
        ),
        (
            "@memo(a: (b.c: 1))::(a.b: 2)\n",
            "duplicate key `a.b`: first written at 1:11",
            22,
        ),
        (
            "@memo(a.b: (c: 1))::(a.b.c: 2)\n",
            "duplicate key `a.b.c`: first written at 1:13",
            22,
        ),
        (
            "@memo(){ a.b: 1 }::meta(a: 2)\n",
            "duplicate key `a`: first written at 1:10",
            25,
        ),
        (
            "@memo(){ a: 1 }::meta(a.b: 2)\n",
            "duplicate key `a`: first written at 1:10",
            23,
        ),
        (
            "@memo(a.x: 1, \"a.y\": 2)::(\"a.y\": 3)\n",
            "duplicate key `a.y`: first written at 1:15",
            27,
        ),
    ] {
        let e = refusal(file(src), src).located_in(src);
        assert_eq!(e.message, message, "{src:?}");
        assert_eq!((e.line, e.column), (1, second_col), "{src:?}");
    }
}
