use crate::{Document, EditError};
use tomet_ast::cotomet::{Member, Scope, Tuple, Value};
use tomet_scalar::Scalar;

fn text(s: &str) -> Value {
    Value::Scalar(Scalar::Text(s.to_string()))
}

fn int(n: i64) -> Value {
    Value::Scalar(Scalar::Int(n))
}

fn boolean(b: bool) -> Value {
    Value::Scalar(Scalar::Bool(b))
}

fn val_text(s: &str) -> Member {
    Member::Value(text(s))
}

fn val_int(n: i64) -> Member {
    Member::Value(int(n))
}

fn val_bool(b: bool) -> Member {
    Member::Value(boolean(b))
}

fn tuple_map(entries: &[(&str, Value)]) -> Value {
    Value::Tuple(Tuple::from_named(
        entries.iter().map(|(k, v)| (k.to_string(), v.clone())),
    ))
}

fn list(values: Vec<Value>) -> Value {
    Value::Tuple(Tuple::from_unnamed(values))
}

fn scope(entries: Vec<(&str, Member)>) -> Scope {
    Scope::from_entries(entries.into_iter().map(|(k, m)| (k.to_string(), m)))
}

#[test]
fn parse_preserves_source_byte_identically_and_rejects_invalid_syntax() {
    let src = r##"::kind(shelf, version: "0.1.0")
::use(docs)

// Leading section comment
book {
  title: "tomet-shelf docs" // inline comment
  lang:  en
}

/* Block comment */
ui.markers.enable: true
ui.markers.color:  "#f97316"
"a.b": 1
1.0: numeric-key
true: kw-key
empty: ()
empty_scope {}
list: (a, b, c)
call: enum(card, 2)
icon: @ui.icon(flame, color: "#f97316")
inline: (x: 1, y: 2)
note: | content, written as a `|` run
      | over two lines
"##;

    let doc = Document::parse(src).expect("valid cotomet document");
    assert_eq!(doc.as_str(), src);
    assert_eq!(doc.to_string(), src);
    assert_eq!(doc.header().len(), 2);

    // Rejects expressions, type slots, holes, duplicate keys, conflicts, bare root values.
    for invalid in [
        "a: $(var)\n",
        "a: <$string>\n",
        "a: <?matcher>\n",
        "a: 1\na: 2\n",
        "a.b: 1\na.b.c: 2\n",
        "a {\n  b: 1\n",
        "42\n",
    ] {
        assert!(
            matches!(Document::parse(invalid), Err(EditError::Syntax(_))),
            "expected syntax error for {invalid:?}"
        );
    }
}

#[test]
fn logical_path_resolution_preserves_exact_member_kind() {
    let src = r#"
a.b: 1
c {
  d: 2
}
e.f {
  g: 3
}
h: (i: 4, j: (k: 5))
book {
  title: "Part 1"
}
book {
  lang: en
}
"a.b": literal-dot
1.0: literal-float
true: literal-bool
arr: (10, 20)
mixed: (10, k: 20)
call: rgb(1, 2, 3)
empty_scope {}
empty_tuple: ()
"#;

    let doc = Document::parse(src).unwrap();
    assert_eq!(doc.get(&[]), None);
    assert_eq!(doc.get(&["a", "b"]), Some(&val_int(1)));
    assert_eq!(doc.get(&["c", "d"]), Some(&val_int(2)));
    assert_eq!(doc.get(&["e", "f", "g"]), Some(&val_int(3)));
    assert_eq!(doc.get(&["h", "i"]), Some(&val_int(4)));
    assert_eq!(doc.get(&["h", "j", "k"]), Some(&val_int(5)));
    assert_eq!(doc.get(&["book", "title"]), Some(&val_text("Part 1")));
    assert_eq!(doc.get(&["book", "lang"]), Some(&val_text("en")));

    // Strict Scope vs Value(Tuple) distinction is preserved on `get`.
    assert!(matches!(doc.get(&["c"]), Some(Member::Scope(_))));
    assert!(matches!(
        doc.get(&["h"]),
        Some(Member::Value(Value::Tuple(_)))
    ));
    assert_eq!(
        doc.get(&["empty_scope"]),
        Some(&Member::Scope(Scope::new()))
    );
    assert_eq!(
        doc.get(&["empty_tuple"]),
        Some(&Member::Value(Value::Tuple(Tuple::new())))
    );

    // Quoted and numeric keys stay single-segment literal keys.
    assert_eq!(doc.get(&["a.b"]), Some(&val_text("literal-dot")));
    assert_eq!(doc.get(&["1.0"]), Some(&val_text("literal-float")));
    assert_eq!(doc.get(&["1", "0"]), None);
    assert_eq!(doc.get(&["true"]), Some(&val_text("literal-bool")));

    // Non-container leaves (unnamed/mixed tuple, call) are not descendible.
    assert_eq!(doc.get(&["arr", "0"]), None);
    assert_eq!(doc.get(&["mixed", "k"]), None);
    assert_eq!(doc.get(&["call", "0"]), None);
    assert_eq!(doc.get(&["missing"]), None);
}

#[test]
fn strict_scope_vs_tuple_value_round_trips_and_switches_in_place() {
    let mut doc = Document::parse("").unwrap();

    // Setting Member::Value(Tuple) stays `key: (...)`, never promoted to `name { ... }`.
    let closed = tuple_map(&[("a", int(1)), ("b", int(2))]);
    doc.set(&["closed"], Member::Value(closed.clone())).unwrap();
    // Setting empty Member::Scope writes `name {}`, never demoted to `key: ()`.
    doc.set(&["open_empty"], Member::Scope(Scope::new()))
        .unwrap();
    // Setting empty Member::Value(Tuple) writes `key: ()`.
    doc.set(&["closed_empty"], Member::Value(Value::Tuple(Tuple::new())))
        .unwrap();
    // Setting non-empty Member::Scope writes `name { ... }`.
    doc.set(
        &["open_block"],
        Member::Scope(scope(vec![("x", val_int(10))])),
    )
    .unwrap();

    assert_eq!(
        doc.as_str(),
        "\
closed: (a: 1, b: 2)
open_empty {}
closed_empty: ()
open_block {
  x: 10
}"
    );
    assert_eq!(doc.get(&["closed"]), Some(&Member::Value(closed.clone())));
    assert_eq!(doc.get(&["open_empty"]), Some(&Member::Scope(Scope::new())));
    assert_eq!(
        doc.get(&["closed_empty"]),
        Some(&Member::Value(Value::Tuple(Tuple::new())))
    );
    assert_eq!(
        doc.get(&["open_block"]),
        Some(&Member::Scope(scope(vec![("x", val_int(10))])))
    );

    // Switch in place: NAMED_ENTRY -> SCOPE and SCOPE -> NAMED_ENTRY, preserving inline comments.
    let src = "\
outer {
  as_tuple: (a: 1) // tuple comment
  as_scope {
    x: 1
  } // scope comment
}
";
    let mut doc2 = Document::parse(src).unwrap();
    doc2.set(
        &["outer", "as_tuple"],
        Member::Scope(scope(vec![("a", val_int(1))])),
    )
    .unwrap();
    doc2.set(
        &["outer", "as_scope"],
        Member::Value(tuple_map(&[("x", int(1))])),
    )
    .unwrap();

    assert_eq!(
        doc2.as_str(),
        "\
outer {
  as_tuple {
    a: 1
  } // tuple comment
  as_scope: (x: 1) // scope comment
}
"
    );

    // Switch non-empty SCOPE to empty SCOPE stays `name {}`.
    doc2.set(&["outer", "as_tuple"], Member::Scope(Scope::new()))
        .unwrap();
    assert_eq!(
        doc2.as_str(),
        "\
outer {
  as_tuple {} // tuple comment
  as_scope: (x: 1) // scope comment
}
"
    );
    assert_eq!(
        doc2.get(&["outer", "as_tuple"]),
        Some(&Member::Scope(Scope::new()))
    );
}

#[test]
fn updating_map_entry_preserves_comments_key_spelling_and_alignment() {
    let src = "\
// top comment
\"title\":   \"Old Title\" // keep trailing comment
count:     10 /* keep block comment */
\"a.b\":     false
1.0:       first
multiline:
  old
a.b.c:     42 // dotted trailing
";

    let mut doc = Document::parse(src).unwrap();
    doc.set(&["title"], val_text("New Title")).unwrap();
    doc.set(&["count"], val_int(99)).unwrap();
    doc.set(&["a.b"], val_bool(true)).unwrap();
    doc.set(&["1.0"], val_text("second")).unwrap();
    doc.set(&["multiline"], val_text("new")).unwrap();
    doc.set(&["a", "b", "c"], val_int(7)).unwrap();

    assert_eq!(
        doc.as_str(),
        "\
// top comment
\"title\":   \"New Title\" // keep trailing comment
count:     99 /* keep block comment */
\"a.b\":     true
1.0:       second
multiline:
  new
a.b.c:     7 // dotted trailing
"
    );
}

#[test]
fn updating_scope_handles_scopes_and_values_while_preserving_indent_and_comments() {
    let src = "\
// leading comment
outer {
  book {
    title: \"Old\"
  } // end book
  ui.markers {
    enable: true
  } // end markers
  scalar_target {
    x: 1
  } // end scalar
}
";

    let mut doc = Document::parse(src).unwrap();
    doc.set(
        &["outer", "book"],
        Member::Scope(scope(vec![
            ("title", val_text("New Guide")),
            ("lang", val_text("en")),
        ])),
    )
    .unwrap();
    doc.set(
        &["outer", "ui", "markers"],
        Member::Scope(scope(vec![("color", val_text("red"))])),
    )
    .unwrap();
    doc.set(
        &["outer", "scalar_target"],
        Member::Value(Value::Tuple(Tuple::new())),
    )
    .unwrap();

    assert_eq!(
        doc.as_str(),
        "\
// leading comment
outer {
  book {
    title: \"New Guide\"
    lang: en
  } // end book
  ui.markers {
    color: red
  } // end markers
  scalar_target: () // end scalar
}
"
    );

    // Updating a scope to a scalar.
    doc.set(&["outer", "book"], val_text("inline-now")).unwrap();
    assert!(doc.as_str().contains("  book: inline-now // end book\n"));
    assert_eq!(doc.get(&["outer", "book"]), Some(&val_text("inline-now")));
}

#[test]
fn updating_prefix_spanning_multiple_entries_leaves_no_stale_siblings() {
    let src = "\
// keep me
a.b: 1 // comment on first
a.c: 2
other: 3
";
    let mut doc = Document::parse(src).unwrap();
    doc.set(&["a"], val_int(99)).unwrap();
    assert_eq!(
        doc.as_str(),
        "\
// keep me
a: 99 // comment on first
other: 3
"
    );

    let mut doc2 = Document::parse(src).unwrap();
    doc2.set(
        &["a"],
        Member::Scope(scope(vec![("x", val_int(10)), ("y", val_int(20))])),
    )
    .unwrap();
    assert_eq!(
        doc2.as_str(),
        "\
// keep me
a {
  x: 10
  y: 20
} // comment on first
other: 3
"
    );

    // Reopened scopes + dotted entry across levels.
    let reopened = "\
ui {
  markers {
    enable: true
  }
}
other: 1
ui.markers.color: red
ui.markers {
  strikethrough: false
}
";
    let mut doc3 = Document::parse(reopened).unwrap();
    doc3.set(&["ui", "markers"], val_bool(false)).unwrap();
    assert_eq!(doc3.get(&["ui", "markers"]), Some(&val_bool(false)));
    assert_eq!(doc3.get(&["other"]), Some(&val_int(1)));
    assert_eq!(
        doc3.as_str(),
        "\
ui {
  markers: false
}
other: 1
"
    );
}

#[test]
fn adding_keys_follows_existing_style_and_quotes_non_bare_segments() {
    let src_scope = "\
outer {
    a: 1
    empty {}
    cfg.x.y: 10
}
";
    let mut doc = Document::parse(src_scope).unwrap();
    doc.set(&["outer", "b"], val_int(2)).unwrap();
    doc.set(&["outer", "empty", "k"], val_text("v")).unwrap();
    doc.set(&["outer", "cfg", "x", "z"], val_int(20)).unwrap();
    doc.set(&["outer", "cfg", "x", "a.b"], val_int(30)).unwrap();

    assert_eq!(doc.get(&["outer", "b"]), Some(&val_int(2)));
    assert_eq!(doc.get(&["outer", "empty", "k"]), Some(&val_text("v")));
    assert_eq!(doc.get(&["outer", "cfg", "x", "z"]), Some(&val_int(20)));
    assert_eq!(doc.get(&["outer", "cfg", "x", "a.b"]), Some(&val_int(30)));
    assert_eq!(
        doc.as_str(),
        "\
outer {
    a: 1
    empty {
      k: v
    }
    cfg.x.y: 10
    cfg.x.z: 20
    cfg {
      x {
        \"a.b\": 30
      }
    }
    b: 2
}
"
    );

    // Sibling dotted entries at root.
    let src_dotted = "\
ui.markers.enable: true
other: 1
";
    let mut doc2 = Document::parse(src_dotted).unwrap();
    doc2.set(&["ui", "markers", "color"], val_text("red"))
        .unwrap();
    assert_eq!(
        doc2.as_str(),
        "\
ui.markers.enable: true
ui.markers.color: red
other: 1
"
    );
    // Numeric segment `"1.0"` cannot be bare dotted -> falls back to SCOPE syntax.
    doc2.set(&["ui", "markers", "1.0", "val"], val_int(5))
        .unwrap();
    assert_eq!(
        doc2.get(&["ui", "markers", "1.0", "val"]),
        Some(&val_int(5))
    );
    assert!(doc2.as_str().contains("\"1.0\" {\n"));

    // Inline ARGS tuples (single-line, empty, multiline, and dotted inside ARGS).
    let src_args = "\
single: (b: 1)
empty: ()
multi: (
  first: 1,
)
dotted_args: (x.y: 1)
";
    let mut doc3 = Document::parse(src_args).unwrap();
    doc3.set(&["single", "c"], val_int(2)).unwrap();
    doc3.set(&["empty", "k"], val_text("v")).unwrap();
    doc3.set(&["multi", "second"], val_int(2)).unwrap();
    doc3.set(&["dotted_args", "x", "z"], val_int(2)).unwrap();
    doc3.set(&["dotted_args", "x", "p.q"], val_int(3)).unwrap();

    assert_eq!(doc3.get(&["single", "c"]), Some(&val_int(2)));
    assert_eq!(doc3.get(&["empty", "k"]), Some(&val_text("v")));
    assert_eq!(doc3.get(&["multi", "second"]), Some(&val_int(2)));
    assert_eq!(doc3.get(&["dotted_args", "x", "z"]), Some(&val_int(2)));
    assert_eq!(doc3.get(&["dotted_args", "x", "p.q"]), Some(&val_int(3)));
    assert!(doc3.as_str().contains("single: (b: 1, c: 2)\n"));
    assert!(doc3.as_str().contains("empty: (k: v)\n"));
    assert!(
        doc3.as_str()
            .contains("multi: (\n  first: 1,\n  second: 2,\n)\n")
    );

    // Brand new top-level entries appended via cotomet-print.
    let mut empty_doc = Document::parse("").unwrap();
    empty_doc.set(&["title"], val_text("Guide")).unwrap();
    assert_eq!(empty_doc.as_str(), "title: Guide");
    empty_doc.set(&["a.b", "c"], val_int(42)).unwrap();
    assert_eq!(
        empty_doc.as_str(),
        "\
title: Guide
\"a.b\" {
  c: 42
}"
    );
    assert_eq!(empty_doc.get(&["a.b", "c"]), Some(&val_int(42)));
}

#[test]
fn removing_keys_preserves_comments_and_prunes_empty_scopes_recursively() {
    let src = "\
// header comment
keep_empty {}

a {
  b {
    c: 1
  }
}

commented_scope {
  // preserve this empty scope because of me
  x: 1
}

// before d
d: 4

// after d
e: 5
";
    let mut doc = Document::parse(src).unwrap();

    assert!(!doc.remove(&["missing"]).unwrap());
    assert!(!doc.remove(&["d", "nested"]).unwrap());

    // Recursive empty parent pruning stops before `keep_empty` and header comment.
    assert!(doc.remove(&["a", "b", "c"]).unwrap());
    assert_eq!(doc.get(&["a"]), None);
    assert_eq!(
        doc.get(&["keep_empty"]),
        Some(&Member::Scope(Scope::new()))
    );

    // Scope containing a comment is NOT pruned when its last entry is removed.
    assert!(doc.remove(&["commented_scope", "x"]).unwrap());
    assert_eq!(
        doc.get(&["commented_scope"]),
        Some(&Member::Scope(Scope::new()))
    );

    // Single entry removal keeps surrounding blank lines and comments intact.
    assert!(doc.remove(&["d"]).unwrap());

    assert_eq!(
        doc.as_str(),
        "\
// header comment
keep_empty {}


commented_scope {
  // preserve this empty scope because of me
}

// before d

// after d
e: 5
"
    );

    // Removing a prefix spanning multiple dotted entries + scopes across levels.
    let multi = "\
ui {
  markers {
    enable: true
  }
}
ui.markers.color: red
ui.markers.size: 12
keep: true
";
    let mut doc2 = Document::parse(multi).unwrap();
    assert!(doc2.remove(&["ui", "markers"]).unwrap());
    assert_eq!(doc2.as_str(), "keep: true\n");

    // Removing entries inside inline ARGS tuples.
    let inline = "cfg: (a: 1, b: 2, c: 3)\n";
    let mut doc3 = Document::parse(inline).unwrap();
    assert!(doc3.remove(&["cfg", "b"]).unwrap());
    assert_eq!(doc3.as_str(), "cfg: (a: 1, c: 3)\n");
    assert!(doc3.remove(&["cfg", "a"]).unwrap());
    assert_eq!(doc3.as_str(), "cfg: (c: 3)\n");
    assert!(doc3.remove(&["cfg", "c"]).unwrap());
    assert_eq!(doc3.as_str(), "cfg: ()\n");
}

#[test]
fn errors_for_empty_path_and_conflicts() {
    let src = "\
scalar: 1
call: rgb(1, 2, 3)
elem: @icon(flame)
arr: (10, 20)
mixed: (10, b: 20)
";
    let mut doc = Document::parse(src).unwrap();

    assert_eq!(doc.set(&[], val_int(1)), Err(EditError::EmptyPath));
    assert_eq!(doc.remove(&[]), Err(EditError::EmptyPath));
    assert_eq!(
        doc.set_attribute_arg("upstream", &[], val_int(1)),
        Err(EditError::EmptyPath)
    );
    assert_eq!(
        doc.remove_attribute_arg("upstream", &[]),
        Err(EditError::EmptyPath)
    );

    for key in ["scalar", "call", "elem", "arr", "mixed"] {
        let err = doc.set(&[key, "sub"], val_int(2)).unwrap_err();
        assert!(
            matches!(err, EditError::Conflict { ref path, .. } if path == &[key.to_string()]),
            "unexpected error for {key}: {err:?}"
        );
    }
}

#[test]
fn apply_scope_diffs_minimally_and_preserves_scope_vs_tuple_strictly() {
    let src = r##"::kind(shelf)

// Book metadata -- untouched block below
book {
  title: "tomet-shelf docs" // keep this exact comment
  lang:  en
  dest:  dist
}

// UI settings
ui.markers {
  enable: true
  color:  "#f97316" // will change
  drop:   legacy
}

inline: (a: 1, b: 2)
switch_to_tuple {
  k: 1
}
switch_to_scope: (k: 2)
"a.tmt": keep-me
tags: (alpha, beta)
nan_val: float(nan) // keep NaN comment
"##;

    let mut doc = Document::parse(src).unwrap();
    let mut target = doc.body().clone();

    target
        .get_scope_mut("book")
        .unwrap()
        .set_value("dest", text("public"));
    let markers = target
        .get_scope_mut("ui")
        .unwrap()
        .get_scope_mut("markers")
        .unwrap();
    markers.set_value("color", text("#22c55e"));
    markers.remove("drop");
    markers.set_value("strikethrough", boolean(false));

    target
        .get_value_mut("inline")
        .unwrap()
        .as_tuple_mut()
        .unwrap()
        .set("c", int(3));
    target.set_value("switch_to_tuple", tuple_map(&[("k", int(1))]));
    target.set_scope("switch_to_scope", scope(vec![("k", val_int(2))]));
    target.set_value("tags", list(vec![text("alpha"), text("gamma")]));
    target.set_scope("added_scope", scope(vec![("nested", val_bool(true))]));
    target.set_value("added_tuple", tuple_map(&[("x", int(9))]));
    target.set_scope("empty_scope", Scope::new());

    doc.apply_scope(&target).unwrap();

    // Untouched comments, headers, alignment, and blocks stay byte-identical.
    assert!(doc.as_str().starts_with("::kind(shelf)\n\n// Book metadata -- untouched block below\nbook {\n  title: \"tomet-shelf docs\" // keep this exact comment\n  lang:  en\n  dest:  public\n}\n"));
    assert!(doc.as_str().contains("  color:  #22c55e // will change\n"));
    assert!(!doc.as_str().contains("drop"));
    assert!(doc.as_str().contains("  strikethrough: false\n"));
    assert!(doc.as_str().contains("inline: (a: 1, b: 2, c: 3)\n"));
    assert!(doc.as_str().contains("switch_to_tuple: (k: 1)\n"));
    assert!(doc.as_str().contains("switch_to_scope {\n  k: 2\n}\n"));
    assert!(doc.as_str().contains("\"a.tmt\": keep-me\n"));
    assert!(doc.as_str().contains("tags: (alpha, gamma)\n"));
    assert!(
        doc.as_str()
            .contains("nan_val: float(nan) // keep NaN comment\n")
    );
    assert!(doc.as_str().contains("added_scope {\n  nested: true\n}\n"));
    assert!(doc.as_str().contains("added_tuple: (x: 9)\n"));
    assert!(doc.as_str().ends_with("empty_scope {}\n"));

    // Verify full AST equality (replacing NaN with finite int for PartialEq check).
    let mut check_doc = doc.clone();
    check_doc.set(&["nan_val"], val_int(0)).unwrap();
    target.set_value("nan_val", int(0));
    assert_eq!(check_doc.body(), &target);
}

#[test]
fn apply_scope_handles_empty_targets_and_replaces_all_keys_without_moving_scope() {
    let src = "\
// comment above a
a {
  b: 1
}
c {
  d: 2
}
other: 2
";
    let mut doc = Document::parse(src).unwrap();
    let target = scope(vec![
        ("a", Member::Scope(scope(vec![("x", val_int(9))]))),
        ("c", Member::Scope(Scope::new())),
        ("other", val_int(2)),
    ]);
    doc.apply_scope(&target).unwrap();
    assert_eq!(doc.body(), &target);
    assert_eq!(
        doc.as_str(),
        "\
// comment above a
a {
  x: 9
}
c {}
other: 2
"
    );

    // Empty target removes all keys while keeping header comment.
    doc.apply_scope(&Scope::new()).unwrap();
    assert_eq!(doc.body(), &Scope::new());
    assert_eq!(doc.as_str(), "// comment above a\n");
}

#[test]
fn remove_ignores_mixed_tuples_and_set_updates_escaped_keys_and_crlf() {
    let src = "mixed: (10, k: 20)\r\n\"a\\\"b\": \"line1\\nline2\" // comment\r\n";
    let mut doc = Document::parse(src).unwrap();
    assert!(!doc.remove(&["mixed", "k"]).unwrap());
    assert_eq!(doc.as_str(), src);

    doc.set(&["a\"b"], val_text("updated")).unwrap();
    assert_eq!(doc.get(&["a\"b"]), Some(&val_text("updated")));
    assert_eq!(
        doc.as_str(),
        "mixed: (10, k: 20)\r\n\"a\\\"b\": updated // comment\r\n"
    );
}

#[test]
fn header_attribute_inspection_and_editing_in_existing_declarations() {
    let src = r#"::kind(shelf, version: "1.0")
::ns.meta(author: alice)
::upstream(
  // pinned upstream
  core {
    url: "https://example.com/core"
  },
)

book {
  title: "Docs"
}
"#;

    let mut doc = Document::parse(src).unwrap();

    // `attribute` matches bare and namespaced names.
    assert!(doc.attribute("kind").is_some());
    assert!(doc.attribute("ns.meta").is_some());
    assert!(doc.attribute("meta").is_none());
    assert!(doc.attribute("missing").is_none());

    // `get_attribute_arg` reads alongside positional args and nested scopes.
    assert_eq!(doc.get_attribute_arg("kind", &[]), None);
    assert_eq!(
        doc.get_attribute_arg("kind", &["version"]),
        Some(val_text("1.0"))
    );
    assert_eq!(
        doc.get_attribute_arg("ns.meta", &["author"]),
        Some(val_text("alice"))
    );
    assert_eq!(
        doc.get_attribute_arg("upstream", &["core", "url"]),
        Some(val_text("https://example.com/core"))
    );
    assert_eq!(doc.get_attribute_arg("upstream", &["missing"]), None);

    // Update existing arg alongside positional arg.
    doc.set_attribute_arg("kind", &["version"], val_text("2.0"))
        .unwrap();
    // Insert new arg into single-line attribute alongside positional arg.
    doc.set_attribute_arg("kind", &["draft"], val_bool(false))
        .unwrap();
    // Update nested scope arg and insert sibling inside multiline attribute.
    doc.set_attribute_arg(
        "upstream",
        &["core", "url"],
        val_text("https://example.com/core-v2"),
    )
    .unwrap();
    doc.set_attribute_arg("upstream", &["core", "rev"], val_text("main"))
        .unwrap();
    doc.set_attribute_arg(
        "upstream",
        &["extra"],
        Member::Scope(scope(vec![("url", val_text("https://example.com/extra"))])),
    )
    .unwrap();

    assert_eq!(
        doc.as_str(),
        r#"::kind(shelf, version: "2.0", draft: false)
::ns.meta(author: alice)
::upstream(
  // pinned upstream
  core {
    url: "https://example.com/core-v2"
    rev: main
  },
  extra {
    url: "https://example.com/extra"
  }
)

book {
  title: "Docs"
}
"#
    );
    assert_eq!(
        doc.get_attribute_arg("kind", &["draft"]),
        Some(val_bool(false))
    );
    assert_eq!(
        doc.get_attribute_arg("upstream", &["extra", "url"]),
        Some(val_text("https://example.com/extra"))
    );
}

#[test]
fn set_attribute_arg_inserts_new_declaration_cleanly_in_header_region() {
    // 1. After existing header declarations.
    let with_header = "::kind(shelf)\n\nbook {\n  title: \"Docs\"\n}\n";
    let mut doc1 = Document::parse(with_header).unwrap();
    doc1.set_attribute_arg(
        "upstream",
        &["foo"],
        Member::Scope(scope(vec![("url", val_text("https://example.com/foo"))])),
    )
    .unwrap();
    assert_eq!(
        doc1.as_str(),
        "::kind(shelf)\n::upstream(foo { url: \"https://example.com/foo\" })\n\nbook {\n  title: \"Docs\"\n}\n"
    );

    // 2. No header declarations, no leading comments.
    let body_only = "book {\n  title: \"Docs\"\n}\n";
    let mut doc2 = Document::parse(body_only).unwrap();
    doc2.set_attribute_arg("upstream", &["a"], val_int(1))
        .unwrap();
    assert_eq!(
        doc2.as_str(),
        "::upstream(a: 1)\n\nbook {\n  title: \"Docs\"\n}\n"
    );

    // 3. No header declarations, with leading file comment + blank line.
    let leading_comment_blank = "// File header\n\nbook {\n  title: \"Docs\"\n}\n";
    let mut doc3 = Document::parse(leading_comment_blank).unwrap();
    doc3.set_attribute_arg("upstream", &["a"], val_int(1))
        .unwrap();
    assert_eq!(
        doc3.as_str(),
        "// File header\n::upstream(a: 1)\n\nbook {\n  title: \"Docs\"\n}\n"
    );

    // 4. No header declarations, with leading file comment directly above body.
    let leading_comment_tight = "// File header\nbook {\n  title: \"Docs\"\n}\n";
    let mut doc4 = Document::parse(leading_comment_tight).unwrap();
    doc4.set_attribute_arg("upstream", &["a"], val_int(1))
        .unwrap();
    assert_eq!(
        doc4.as_str(),
        "// File header\n::upstream(a: 1)\n\nbook {\n  title: \"Docs\"\n}\n"
    );

    // 5. Empty document.
    let mut doc5 = Document::parse("").unwrap();
    doc5.set_attribute_arg("upstream", &["foo", "url"], val_text("https://a.test"))
        .unwrap();
    assert_eq!(
        doc5.as_str(),
        "::upstream(foo { url: \"https://a.test\" })"
    );
    assert_eq!(
        doc5.get_attribute_arg("upstream", &["foo", "url"]),
        Some(val_text("https://a.test"))
    );
}

#[test]
fn remove_attribute_arg_and_remove_attribute_prune_cleanly_while_preserving_comments() {
    let src = r#"::kind(shelf, version: "1.0")
::upstream(a: 1, b: 2)
::nested(foo { url: "https://example.com" })
::commented(
  // keep this declaration
  x: 1
)

book {
  title: "Docs"
}
"#;

    let mut doc = Document::parse(src).unwrap();

    // Missing attribute or path returns Ok(false).
    assert!(!doc.remove_attribute("missing").unwrap());
    assert!(!doc.remove_attribute_arg("missing", &["a"]).unwrap());
    assert!(!doc.remove_attribute_arg("upstream", &["z"]).unwrap());

    // Removing keyed arg when positional arg remains keeps `::kind(shelf)`.
    assert!(doc.remove_attribute_arg("kind", &["version"]).unwrap());
    assert!(doc.as_str().starts_with("::kind(shelf)\n"));

    // Removing one arg keeps the other; removing the last arg deletes `::upstream(...)`.
    assert!(doc.remove_attribute_arg("upstream", &["a"]).unwrap());
    assert!(doc.as_str().contains("::upstream(b: 2)\n"));
    assert!(doc.remove_attribute_arg("upstream", &["b"]).unwrap());
    assert!(!doc.as_str().contains("::upstream"));
    assert!(doc.attribute("upstream").is_none());

    // Removing the only leaf inside a nested scope prunes the scope AND deletes `::nested(...)`.
    assert!(doc.remove_attribute_arg("nested", &["foo", "url"]).unwrap());
    assert!(!doc.as_str().contains("::nested"));
    assert!(doc.attribute("nested").is_none());

    // Removing the last arg in a declaration with an interior comment keeps the declaration.
    assert!(doc.remove_attribute_arg("commented", &["x"]).unwrap());
    assert!(
        doc.as_str()
            .contains("::commented(\n  // keep this declaration\n)\n")
    );
    assert!(doc.attribute("commented").is_some());

    // `remove_attribute` deletes the declaration line cleanly.
    assert!(doc.remove_attribute("commented").unwrap());
    assert!(!doc.as_str().contains("::commented"));
    assert_eq!(
        doc.as_str(),
        "::kind(shelf)\n\nbook {\n  title: \"Docs\"\n}\n"
    );
}

#[test]
fn quoted_segments_in_dotted_paths_and_scope_heads_edit_cleanly() {
    let src = r#""path/"."path/"."file.ext": value
"a"."b" {
  "c": 1
}
a."b.c".d: 2
"#;

    let mut doc = Document::parse(src).expect("valid quoted dotted paths");
    assert_eq!(
        doc.get(&["path/", "path/", "file.ext"]),
        Some(&val_text("value"))
    );
    assert_eq!(doc.get(&["a", "b", "c"]), Some(&val_int(1)));
    assert_eq!(doc.get(&["a", "b.c", "d"]), Some(&val_int(2)));

    // Updating a leaf value in a quoted dotted path preserves the key spelling.
    doc.set(&["path/", "path/", "file.ext"], val_text("updated"))
        .unwrap();
    assert!(
        doc.as_str()
            .contains("\"path/\".\"path/\".\"file.ext\": updated\n")
    );
    assert_eq!(
        doc.get(&["path/", "path/", "file.ext"]),
        Some(&val_text("updated"))
    );

    // Updating inside a quoted dotted scope preserves its head.
    doc.set(&["a", "b", "c"], val_int(99)).unwrap();
    assert!(doc.as_str().contains("\"a\".\"b\" {\n  \"c\": 99\n}"));
    assert_eq!(doc.get(&["a", "b", "c"]), Some(&val_int(99)));

    // Switching a quoted dotted scope to a value preserves the full head.
    doc.set(&["a", "b"], val_int(7)).unwrap();
    assert!(doc.as_str().contains("\"a\".\"b\": 7\n"));
    assert_eq!(doc.get(&["a", "b"]), Some(&val_int(7)));

    // Removing a mixed dotted entry works cleanly.
    assert!(doc.remove(&["a", "b.c", "d"]).unwrap());
    assert_eq!(doc.get(&["a", "b.c", "d"]), None);
}

#[test]
fn content_is_set_as_a_run_where_the_line_ends_and_bracketed_where_it_goes_on() {
    let prose = |src: &str| {
        Document::parse(&format!("x: {src}\n"))
            .unwrap()
            .body()
            .get_value("x")
            .unwrap()
            .clone()
    };
    let content = prose("| one\n   | two");

    let mut doc = Document::parse("page {\n  title: T // kept\n  note: old\n}\n").unwrap();
    doc.set(&["page", "note"], Member::Value(content.clone()))
        .unwrap();
    assert_eq!(
        doc.as_str(),
        "page {\n  title: T // kept\n  note: | one\n        | two\n}\n"
    );

    doc.set(&["page", "title"], Member::Value(content.clone()))
        .unwrap();
    assert_eq!(
        doc.as_str(),
        "page {\n  title: [one\ntwo] // kept\n  note: | one\n        | two\n}\n"
    );
    assert!(Document::parse(doc.as_str()).is_ok());

    let mut inline = Document::parse("page: (note: old, added: 2026)\n").unwrap();
    inline
        .set(&["page", "note"], Member::Value(content))
        .unwrap();
    assert_eq!(inline.as_str(), "page: (note: [one\ntwo], added: 2026)\n");
    assert!(Document::parse(inline.as_str()).is_ok());
}
