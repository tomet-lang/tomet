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
    assert_eq!(from_val, from_file.body);

    let Value::Tuple(root) = &from_file.body else {
        panic!("expected tuple body");
    };
    let Some(Value::Tuple(book)) = root.get("book") else {
        panic!("expected book scope");
    };
    assert_eq!(
        book.get("title"),
        Some(&Value::Scalar(Scalar::Text("tomet-shelf docs".into())))
    );
    assert_eq!(
        book.get("lang"),
        Some(&Value::Scalar(Scalar::Text("en".into())))
    );

    let Some(Value::Tuple(ui)) = root.get("ui") else {
        panic!("expected ui scope");
    };
    let Some(Value::Tuple(markers)) = ui.get("markers") else {
        panic!("expected markers scope");
    };
    assert_eq!(
        markers.get("enable"),
        Some(&Value::Scalar(Scalar::Bool(true)))
    );
    let Some(Value::Tuple(custom)) = markers.get("custom") else {
        panic!("expected custom tuple");
    };
    assert!(matches!(custom.get("fire"), Some(Value::Element(_))));
    let Some(Value::Tuple(nested)) = custom.get("nested") else {
        panic!("expected dotted key inside tuple to expand");
    };
    assert_eq!(nested.get("flag"), Some(&Value::Scalar(Scalar::Bool(true))));
    assert!(matches!(ui.get("hero_chips"), Some(Value::Tuple(_))));
}

#[test]
fn quoted_keys_and_scopes_do_not_split_on_dot() {
    let src = "\"a.tmt\": 1\n\"a.b\" {\n  c: 2\n}\n";
    let val = parse_value(src).unwrap();
    let file = parse_data_document(src).unwrap();
    assert_eq!(val, file.body);

    let Value::Tuple(root) = &file.body else {
        panic!("expected tuple");
    };
    assert_eq!(root.get("a.tmt"), Some(&Value::Scalar(Scalar::Int(1))));
    let Some(Value::Tuple(ab)) = root.get("a.b") else {
        panic!("expected quoted scope");
    };
    assert_eq!(ab.get("c"), Some(&Value::Scalar(Scalar::Int(2))));
}

#[test]
fn empty_and_reopened_scopes_and_parent_paths_merge() {
    for src in [
        "book {}\n",
        "book {\n  // only a comment\n}\n",
        "book { title: \"a\" }\nbook { lang: en }\n",
        "ui.markers { enable: true }\nui.hero_chips: (status)\n",
    ] {
        assert_eq!(
            parse_value(src).unwrap(),
            parse_data_document(src).unwrap().body,
            "{src:?}"
        );
    }
}

#[test]
fn declaration_header_splits_cleanly_before_scope_and_shifts_spans() {
    let src = "::kind(shelf)\n::meta(id: docs)\n\nbook {\n  title: $(var.title)\n}\n";
    let file = parse_data_document(src).unwrap();
    assert_eq!(file.header.len(), 2);
    assert_eq!(file.header[0].name, Name::bare("kind"));
    assert_eq!(file.header[1].name, Name::bare("meta"));

    let Value::Tuple(root) = &file.body else {
        panic!("expected tuple");
    };
    let Some(Value::Tuple(book)) = root.get("book") else {
        panic!("expected book scope");
    };
    let Some(Value::Expr(interp)) = book.get("title") else {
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
    let Value::Tuple(root) = &file.body else {
        panic!("expected tuple");
    };
    assert_eq!(
        root.get("multi"),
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
        .data
        .args
        .as_ref()
        .unwrap()
        .get("git")
        .unwrap();
    assert!(matches!(ctor_git, Value::Tuple(_)));
    let Value::Tuple(root) = &parsed.body else {
        panic!("expected tuple");
    };
    let Value::Tuple(custom) = root.get("custom").unwrap() else {
        panic!("expected tuple");
    };
    let Value::Tuple(book) = custom.get("book").unwrap() else {
        panic!("expected book scope in tuple");
    };
    assert_eq!(book.get("a"), Some(&Value::Scalar(Scalar::Int(1))));

    let tmt_doc = parse_document("==[ H ]{ ui { theme: dark } }\n").unwrap();
    let Block::Section(sec) = &tmt_doc.body[0] else {
        panic!("expected section");
    };
    assert!(sec.data.meta.as_ref().unwrap().get("ui").is_some());
}
