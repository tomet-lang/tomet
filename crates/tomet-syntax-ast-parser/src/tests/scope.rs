//! Cotomet Scope (`{}`) and bare dotted-key tests for `parse_value` and `parse_data_document`.

use super::*;

#[test]
fn parse_value_and_parse_data_file_lower_scopes_and_dotted_keys_identically() {
    let src = r##"book {
  title: "tomet-shelf docs"
  lang:  en
  dest:  dist
}

build {
  base:    "/tomet-shelf"
  kinds:   ("*", "!config", "!blueprint", "!vocabulary")
  routing: id
}

ui.markers {
  enable:        true
  strikethrough: true
  custom: (
    fire: @icon(flame, color: "#f97316")
    nested.flag: true
  )
}

ui.hero_chips: (
  (status, label: "Status")
  (updated, format: "YYYY-MM-DD")
  (author, label: "Author")
)
"##;

    let from_val = parse_value(src).expect("parse_value");
    let from_file = parse_data_document(src).expect("parse_data_document");
    assert!(from_file.header.is_empty());
    let Value::Tuple(val_tuple) = &from_val else {
        panic!("expected tuple from parse_value");
    };
    assert_eq!(val_tuple.bindings(), from_file.body.bindings());

    let root = &from_file.body;
    let book = root.get_scope("book").expect("expected book scope");
    assert_eq!(
        book.get_value("title"),
        Some(&Value::Scalar(Scalar::Text("tomet-shelf docs".into())))
    );
    assert_eq!(
        book.get_value("lang"),
        Some(&Value::Scalar(Scalar::Text("en".into())))
    );

    let ui = root.get_scope("ui").expect("expected ui scope");
    let markers = ui.get_scope("markers").expect("expected markers scope");
    assert_eq!(
        markers.get_value("enable"),
        Some(&Value::Scalar(Scalar::Bool(true)))
    );
    let Some(Value::Tuple(custom)) = markers.get_value("custom") else {
        panic!("expected custom tuple");
    };
    assert!(matches!(custom.get("fire"), Some(Value::Element(_))));
    let nested = custom
        .get_scope("nested")
        .expect("expected dotted key inside tuple to expand as scope");
    assert_eq!(
        nested.get_value("flag"),
        Some(&Value::Scalar(Scalar::Bool(true)))
    );
    assert!(matches!(ui.get_value("hero_chips"), Some(Value::Tuple(_))));
}

#[test]
fn quoted_keys_and_scopes_do_not_split_on_dot() {
    let src = "\"a.tmt\": 1\n\"a.b\" {\n  c: 2\n}\n";
    let val = parse_value(src).unwrap();
    let file = parse_data_document(src).unwrap();
    let Value::Tuple(val_tuple) = &val else {
        panic!("expected tuple");
    };
    assert_eq!(val_tuple.bindings(), file.body.bindings());

    let root = &file.body;
    assert_eq!(root.get_value("a.tmt"), Some(&Value::Scalar(Scalar::Int(1))));
    let ab = root.get_scope("a.b").expect("expected quoted scope");
    assert_eq!(ab.get_value("c"), Some(&Value::Scalar(Scalar::Int(2))));
}

#[test]
fn empty_and_reopened_scopes_and_parent_paths_merge() {
    for src in [
        "book {}\n",
        "book {\n  // only a comment\n}\n",
        "book { title: \"a\" }\nbook { lang: en }\n",
        "ui.markers { enable: true }\nui.hero_chips: (status)\n",
    ] {
        let Value::Tuple(val_tuple) = parse_value(src).unwrap() else {
            panic!("expected tuple for {src:?}");
        };
        let doc = parse_data_document(src).unwrap();
        assert_eq!(val_tuple.bindings(), doc.body.bindings(), "{src:?}");
    }
}

#[test]
fn declaration_header_splits_cleanly_before_scope_and_shifts_spans() {
    let src = "::kind(shelf)\n::meta(id: docs)\n\nbook {\n  title: $(var.title)\n}\n";
    let file = parse_data_document(src).unwrap();
    assert_eq!(file.header.len(), 2);
    assert_eq!(file.header[0].name, Name::bare("kind"));
    assert_eq!(file.header[1].name, Name::bare("meta"));

    let book = file.body.get_scope("book").expect("expected book scope");
    let Some(Value::Expr(interp)) = book.get_value("title") else {
        panic!("expected interp");
    };
    assert_eq!(&src[interp.span.start..interp.span.end], "$(var.title)");
    assert_eq!(
        &src[interp.expr.span.start..interp.expr.span.end],
        "var.title"
    );

    // Attribute after a scope is rejected with exact line/column.
    let late = "book {\n  title: \"a\"\n}\n::kind(shelf)\n";
    let err = parse_data_document(late).unwrap_err();
    assert!(
        err.message.contains("top of the document"),
        "{}",
        err.message
    );
    assert_eq!((err.line, err.column), (4, 1));

    // Scope on the same line after a declaration is rejected.
    let same_line = "::kind(shelf) book { title: \"a\" }\n";
    let err = parse_data_document(same_line).unwrap_err();
    assert!(
        err.message.contains("stands alone on its line"),
        "{}",
        err.message
    );
}

#[test]
fn error_line_and_column_are_accurate_after_declarations_for_conflicts_and_syntax() {
    let cases = [
        (
            "::kind(shelf)\nbook {\n  title: \"a\"\n}\nbook.title: \"b\"\n",
            "duplicate key `book.title`",
            5,
            1,
        ),
        (
            "::kind(shelf)\nbook: \"foo\"\nbook {\n  title: \"a\"\n}\n",
            "cannot open `book` as a scope",
            3,
            1,
        ),
        (
            "::kind(shelf)\nbook: {\n  title: \"a\"\n}\n",
            "`{` cannot start a value",
            2,
            7,
        ),
        (
            "::kind(shelf)\ncustom: ({ a: 1 })\n",
            "`{` cannot start a value",
            2,
            10,
        ),
        (
            "::kind(shelf)\ncall({ a: 1 })\n",
            "`{` cannot start a value",
            2,
            6,
        ),
        (
            "::kind(shelf)\nbook {\n  title: \"a\"\n",
            "unterminated '{', expected '}'",
            2,
            6,
        ),
    ];

    for (src, msg_part, line, col) in cases {
        let err = parse_data_document(src).expect_err(src);
        assert!(err.message.contains(msg_part), "{src:?}: {}", err.message);
        assert_eq!((err.line, err.column), (line, col), "{src:?}: {err:?}");
    }
}

#[test]
fn single_pass_data_file_handles_double_colon_inside_multiline_strings_and_scopes() {
    let src = "::kind(shelf)\nmulti: \"line 1\n::not_a_decl(1)\nline 3\"\n";
    let file = parse_data_document(src).unwrap();
    assert_eq!(file.header.len(), 1);
    assert_eq!(
        file.body.get_value("multi"),
        Some(&Value::Scalar(Scalar::Text(
            "line 1\n::not_a_decl(1)\nline 3".into()
        )))
    );

    let in_scope = "::kind(shelf)\nbook {\n  ::meta(a: 1)\n}\n";
    let err = parse_data_document(in_scope).unwrap_err();
    assert!(
        err.message.contains("expected 'key: value' entry"),
        "{}",
        err.message
    );
    assert_eq!((err.line, err.column), (3, 3));
}

#[test]
fn scopes_parse_inside_parens_declarations_and_tmt_value_groups() {
    let paren_scope_src =
        "::constructor(git { args.url { type: string } })\ncustom: (book { a: 1 })\n";
    let parsed = parse_data_document(paren_scope_src).unwrap();
    let ctor_git = parsed.header[0]
        .args
        .as_ref()
        .unwrap()
        .get_scope("git")
        .expect("expected git scope in header args");
    assert!(ctor_git.get_scope("args").is_some());

    let Some(Value::Tuple(custom)) = parsed.body.get_value("custom") else {
        panic!("expected tuple");
    };
    let book = custom
        .get_scope("book")
        .expect("expected book scope in tuple");
    assert_eq!(book.get_value("a"), Some(&Value::Scalar(Scalar::Int(1))));

    let tmt_doc = parse_document("==[ H ]{ ui { theme: dark } }\n").unwrap();
    let Block::Section(sec) = &tmt_doc.body[0] else {
        panic!("expected section");
    };
    let ui = sec
        .data
        .meta
        .as_ref()
        .unwrap()
        .get_scope("ui")
        .expect("expected ui scope in Data.meta");
    assert_eq!(
        ui.get_value("theme"),
        Some(&Value::Scalar(Scalar::Text("dark".into())))
    );
}

#[test]
fn scope_and_tuple_stay_distinct_in_ast() {
    let scope_doc = parse_data_document("a { b: 1 }\n").unwrap();
    let tuple_doc = parse_data_document("a: (b: 1)\n").unwrap();

    assert!(scope_doc.body.get_scope("a").is_some());
    assert!(scope_doc.body.get_value("a").is_none());

    assert!(tuple_doc.body.get_value("a").is_some());
    assert!(tuple_doc.body.get_scope("a").is_none());

    assert_ne!(scope_doc.body, tuple_doc.body);
}

#[test]
fn reopened_scope_preserves_all_opening_spans() {
    let src = "book { title: \"a\" }\nbook { lang: en }\nbook { dest: dist }\n";
    let doc = parse_data_document(src).unwrap();
    let book = doc.body.get_scope("book").expect("book scope");
    assert_eq!(book.spans().len(), 3);
    assert_eq!(
        &src[book.spans()[0].start..book.spans()[0].end],
        "{ title: \"a\" }"
    );
    assert_eq!(
        &src[book.spans()[1].start..book.spans()[1].end],
        "{ lang: en }"
    );
    assert_eq!(
        &src[book.spans()[2].start..book.spans()[2].end],
        "{ dest: dist }"
    );
}

#[test]
fn scope_inside_tuple_and_constructor_is_preserved_as_member_scope() {
    let val = parse_value("ctor(1, b { c: 1 })").unwrap();
    let Value::Constructor(name, args) = val else {
        panic!("expected constructor");
    };
    assert_eq!(name, "ctor");
    assert_eq!(args.items(), &[Value::Scalar(Scalar::Int(1))]);
    let b = args.get_scope("b").expect("expected scope `b` in args");
    assert_eq!(b.get_value("c"), Some(&Value::Scalar(Scalar::Int(1))));
    assert!(args.get_value("b").is_none());
}

#[test]
fn numeric_key_scope_rejected_in_tuple_and_meta_but_allowed_in_scope() {
    // Rejected in tuples.
    for src in [
        "(\"0\" { a: 1 })",
        "(\"5\" { a: 1 })",
        "ctor(\"0\" { a: 1 })",
        "ctor(\"5\" { a: 1 })",
    ] {
        let err = parse_value(src).expect_err(src);
        assert!(
            err.message.contains("cannot open a scope"),
            "{src:?}: {}",
            err.message
        );
    }

    // Rejected in `{...}` meta groups.
    for src in ["@el(){ \"0\" { a: 1 } }\n", "@el(){ \"5\" { a: 1 } }\n"] {
        let err = parse_document(src).expect_err(src);
        assert!(
            err.message.contains("cannot open a scope"),
            "{src:?}: {}",
            err.message
        );
    }

    // Allowed inside a Scope and at the root of a keyed-only document.
    let nested = parse_data_document("foo { \"0\" { a: 1 }\n \"5\" { b: 2 } }\n").unwrap();
    let foo = nested.body.get_scope("foo").expect("foo scope");
    assert_eq!(
        foo.get_scope("0").unwrap().get_value("a"),
        Some(&Value::Scalar(Scalar::Int(1)))
    );
    assert_eq!(
        foo.get_scope("5").unwrap().get_value("b"),
        Some(&Value::Scalar(Scalar::Int(2)))
    );

    let root_num = parse_data_document("\"0\" { a: 1 }\n").unwrap();
    assert_eq!(
        root_num.body.get_scope("0").unwrap().get_value("a"),
        Some(&Value::Scalar(Scalar::Int(1)))
    );
}

#[test]
fn data_meta_is_bindings_with_nested_reopened_scopes() {
    let doc = parse_document("@card(){ ui { theme: dark } }::meta(ui { density: compact })\n")
        .unwrap();
    let Block::Element(el) = &doc.body[0] else {
        panic!("expected element");
    };
    let meta = el.data.meta.as_ref().expect("meta bindings");
    let ui = meta.get_scope("ui").expect("ui scope in meta");
    assert_eq!(ui.spans().len(), 2);
    assert_eq!(
        ui.get_value("theme"),
        Some(&Value::Scalar(Scalar::Text("dark".into())))
    );
    assert_eq!(
        ui.get_value("density"),
        Some(&Value::Scalar(Scalar::Text("compact".into())))
    );
}

#[test]
fn quoted_segments_in_dotted_key_paths_and_scope_heads() {
    // `"path/"."path/"."file.ext": value` desugars identically to nested scopes.
    let dotted = parse_data_document("\"path/\".\"path/\".\"file.ext\": value\n").unwrap();
    let nested = parse_data_document("\"path/\" { \"path/\" { \"file.ext\": value } }\n").unwrap();
    assert_eq!(dotted.body.bindings(), nested.body.bindings());

    // 3 distinct segments with dots inside quotes kept literal.
    let doc = parse_data_document(
        "\"path1\".\"path2/\".\"file.ext\": value\n\
         \"a\".\"b\" { \"c\": 1 }\n\
         a.\"b.c\".d: 2\n",
    )
    .unwrap();
    assert_eq!(
        doc.body
            .get_scope("path1")
            .and_then(|s| s.get_scope("path2/"))
            .and_then(|s| s.get_value("file.ext")),
        Some(&Value::Scalar(Scalar::Text("value".into())))
    );
    let ab_dotted = parse_data_document("\"a\".\"b\" { \"c\": 1 }\n").unwrap();
    let ab_nested = parse_data_document("\"a\" { \"b\" { \"c\": 1 } }\n").unwrap();
    assert_eq!(ab_dotted.body.bindings(), ab_nested.body.bindings());
    assert_eq!(
        doc.body
            .get_scope("a")
            .and_then(|s| s.get_scope("b.c"))
            .and_then(|s| s.get_value("d")),
        Some(&Value::Scalar(Scalar::Int(2)))
    );

    // Mixed quoted segment + `<$type>` slot + bare segment.
    let slot_doc = parse_data_document("\"a/\".<$string>.x: <$bool>\n").unwrap();
    let a_scope = slot_doc.body.get_scope("a/").expect("scope `a/`");
    let (slot_key, slot_member) = a_scope.bindings().nth(0).expect("type slot key under `a/`");
    assert_eq!(
        slot_key.as_type_slot().map(|s| s.to_string()).as_deref(),
        Some("<$string>")
    );
    let tomet_ast::Member::Scope(slot_scope) = slot_member else {
        panic!("expected nested scope under type slot");
    };
    assert!(matches!(
        slot_scope.get_value("x"),
        Some(Value::TypeSlot(_))
    ));

    // Type slot inside a quoted dotted path is rejected in pure cotomet data and `{...}` meta groups.
    assert!(crate::parse_cotomet_document("\"a/\".<$string>.x: 1\n").is_err());
    let err = parse_document("@card(){ \"a/\".<$string>.x: 1 }\n").unwrap_err();
    assert!(
        err.message.contains("type slot"),
        "expected type-slot-in-meta error, got: {}",
        err.message
    );

    // Empty quoted segment or whitespace around `.` is rejected.
    for invalid in [
        "\"\".a: 1\n",
        "a.\"\": 1\n",
        "\"a\" . \"b\": 1\n",
        "\"a\". \"b\": 1\n",
        "\"a\" .\"b\": 1\n",
    ] {
        assert!(
            parse_data_document(invalid).is_err(),
            "expected error for {invalid:?}"
        );
    }
}
