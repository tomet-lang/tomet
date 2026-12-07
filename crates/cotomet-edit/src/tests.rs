use crate::{Document, EditError};
use tomet_ast::cotomet::{Tuple, TupleEntry, Value};
use tomet_ast::{Data, Element, Name, Placement};
use tomet_scalar::Scalar;
use tomet_span::Span;

fn text(s: &str) -> Value {
    Value::Scalar(Scalar::Text(s.to_string()))
}

fn int(n: i64) -> Value {
    Value::Scalar(Scalar::Int(n))
}

fn boolean(b: bool) -> Value {
    Value::Scalar(Scalar::Bool(b))
}

fn map(entries: &[(&str, Value)]) -> Value {
    Value::Tuple(Tuple::from_named(
        entries.iter().map(|(k, v)| (k.to_string(), v.clone())),
    ))
}

fn list(values: Vec<Value>) -> Value {
    Value::Tuple(Tuple::from_unnamed(values))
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
list: (a, b, c)
call: enum(card, 2)
icon: @ui.icon(flame, color: "#f97316")
inline: (x: 1, y: 2)
"##;

    let doc = Document::parse(src).expect("valid cotomet document");
    assert_eq!(doc.as_str(), src);
    assert_eq!(doc.to_string(), src);

    // Rejects expressions, type slots, holes, block content, duplicate keys, conflicts, bare root values.
    for invalid in [
        "a: $(var)\n",
        "a: <$string>\n",
        "a: <?matcher>\n",
        "a: [prose]\n",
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
fn logical_path_resolution_unifies_dotted_keys_scopes_and_inline_tuples() {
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
"#;

    let doc = Document::parse(src).unwrap();
    assert_eq!(doc.get(&[]), Some(doc.to_value()));
    assert_eq!(doc.get(&["a", "b"]), Some(int(1)));
    assert_eq!(doc.get(&["c", "d"]), Some(int(2)));
    assert_eq!(doc.get(&["e", "f", "g"]), Some(int(3)));
    assert_eq!(doc.get(&["h", "i"]), Some(int(4)));
    assert_eq!(doc.get(&["h", "j", "k"]), Some(int(5)));
    assert_eq!(doc.get(&["book", "title"]), Some(text("Part 1")));
    assert_eq!(doc.get(&["book", "lang"]), Some(text("en")));

    // Quoted and numeric keys stay single-segment literal keys.
    assert_eq!(doc.get(&["a.b"]), Some(text("literal-dot")));
    assert_eq!(doc.get(&["1.0"]), Some(text("literal-float")));
    assert_eq!(doc.get(&["1", "0"]), None);
    assert_eq!(doc.get(&["true"]), Some(text("literal-bool")));

    // Non-map leaves (unnamed/mixed tuple, call) are not descendible.
    assert_eq!(doc.get(&["arr", "0"]), None);
    assert_eq!(doc.get(&["mixed", "k"]), None);
    assert_eq!(doc.get(&["call", "0"]), None);
    assert_eq!(doc.get(&["missing"]), None);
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
    doc.set(&["title"], text("New Title")).unwrap();
    doc.set(&["count"], int(99)).unwrap();
    doc.set(&["a.b"], boolean(true)).unwrap();
    doc.set(&["1.0"], text("second")).unwrap();
    doc.set(&["multiline"], text("new")).unwrap();
    doc.set(&["a", "b", "c"], int(7)).unwrap();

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
fn updating_scope_handles_maps_and_non_maps_while_preserving_indent_and_comments() {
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
        map(&[("title", text("New Guide")), ("lang", text("en"))]),
    )
    .unwrap();
    doc.set(&["outer", "ui", "markers"], map(&[("color", text("red"))]))
        .unwrap();
    doc.set(&["outer", "scalar_target"], Value::Tuple(Tuple::new()))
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
    doc.set(&["outer", "book"], text("inline-now")).unwrap();
    assert!(doc.as_str().contains("  book: inline-now // end book\n"));
    assert_eq!(doc.get(&["outer", "book"]), Some(text("inline-now")));
}

#[test]
fn updating_prefix_spanning_multiple_entries_leaves_no_stale_siblings() {
    // 1. Multiple dotted entries replaced by a scalar and by a map.
    let src = "\
// keep me
a.b: 1 // comment on first
a.c: 2
other: 3
";
    let mut doc = Document::parse(src).unwrap();
    doc.set(&["a"], int(99)).unwrap();
    assert_eq!(
        doc.as_str(),
        "\
// keep me
a: 99 // comment on first
other: 3
"
    );

    let mut doc2 = Document::parse(src).unwrap();
    doc2.set(&["a"], map(&[("x", int(10)), ("y", int(20))]))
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

    // 2. Reopened scopes + dotted entry across levels.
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
    doc3.set(&["ui", "markers"], boolean(false)).unwrap();
    assert_eq!(doc3.get(&["ui", "markers"]), Some(boolean(false)));
    assert_eq!(doc3.get(&["other"]), Some(int(1)));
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
    // Rule 1: inside existing SCOPE (detecting 4-space child indent, or defaulting to +2 spaces).
    let src_scope = "\
outer {
    a: 1
    empty {}
    cfg.x.y: 10
}
";
    let mut doc = Document::parse(src_scope).unwrap();
    doc.set(&["outer", "b"], int(2)).unwrap();
    doc.set(&["outer", "empty", "k"], text("v")).unwrap();
    doc.set(&["outer", "cfg", "x", "z"], int(20)).unwrap();
    // Segment with literal dot inside scope with dotted sibling falls back to SCOPE syntax.
    doc.set(&["outer", "cfg", "x", "a.b"], int(30)).unwrap();

    assert_eq!(doc.get(&["outer", "b"]), Some(int(2)));
    assert_eq!(doc.get(&["outer", "empty", "k"]), Some(text("v")));
    assert_eq!(doc.get(&["outer", "cfg", "x", "z"]), Some(int(20)));
    assert_eq!(doc.get(&["outer", "cfg", "x", "a.b"]), Some(int(30)));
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

    // Rule 2: sibling dotted entries at root.
    let src_dotted = "\
ui.markers.enable: true
other: 1
";
    let mut doc2 = Document::parse(src_dotted).unwrap();
    doc2.set(&["ui", "markers", "color"], text("red")).unwrap();
    assert_eq!(
        doc2.as_str(),
        "\
ui.markers.enable: true
ui.markers.color: red
other: 1
"
    );
    // Numeric segment `"1.0"` cannot be bare dotted -> falls back to SCOPE syntax.
    doc2.set(&["ui", "markers", "1.0", "val"], int(5)).unwrap();
    assert_eq!(doc2.get(&["ui", "markers", "1.0", "val"]), Some(int(5)));
    assert!(doc2.as_str().contains("\"1.0\" {\n"));

    // Rule 3: inline ARGS tuples (single-line, empty, multiline, and dotted inside ARGS).
    let src_args = "\
single: (b: 1)
empty: ()
multi: (
  first: 1,
)
dotted_args: (x.y: 1)
";
    let mut doc3 = Document::parse(src_args).unwrap();
    doc3.set(&["single", "c"], int(2)).unwrap();
    doc3.set(&["empty", "k"], text("v")).unwrap();
    doc3.set(&["multi", "second"], int(2)).unwrap();
    doc3.set(&["dotted_args", "x", "z"], int(2)).unwrap();
    doc3.set(&["dotted_args", "x", "p.q"], int(3)).unwrap();

    assert_eq!(doc3.get(&["single", "c"]), Some(int(2)));
    assert_eq!(doc3.get(&["empty", "k"]), Some(text("v")));
    assert_eq!(doc3.get(&["multi", "second"]), Some(int(2)));
    assert_eq!(doc3.get(&["dotted_args", "x", "z"]), Some(int(2)));
    assert_eq!(doc3.get(&["dotted_args", "x", "p.q"]), Some(int(3)));
    assert!(doc3.as_str().contains("single: (b: 1, c: 2)\n"));
    assert!(doc3.as_str().contains("empty: (k: v)\n"));
    assert!(
        doc3.as_str()
            .contains("multi: (\n  first: 1,\n  second: 2,\n)\n")
    );

    // Rule 4: brand new top-level entries appended via cotomet-print.
    let mut empty_doc = Document::parse("").unwrap();
    empty_doc.set(&["title"], text("Guide")).unwrap();
    assert_eq!(empty_doc.as_str(), "title: Guide");
    empty_doc.set(&["a.b", "c"], int(42)).unwrap();
    assert_eq!(
        empty_doc.as_str(),
        "\
title: Guide
\"a.b\" {
  c: 42
}"
    );
    assert_eq!(empty_doc.get(&["a.b", "c"]), Some(int(42)));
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

    // Non-existent path -> Ok(false)
    assert!(!doc.remove(&["missing"]).unwrap());
    assert!(!doc.remove(&["d", "nested"]).unwrap());

    // Recursive empty parent pruning stops before `keep_empty` and header comment.
    assert!(doc.remove(&["a", "b", "c"]).unwrap());
    assert_eq!(doc.get(&["a"]), None);
    assert_eq!(doc.get(&["keep_empty"]), Some(Value::Tuple(Tuple::new())));

    // Scope containing a comment is NOT pruned when its last entry is removed.
    assert!(doc.remove(&["commented_scope", "x"]).unwrap());
    assert_eq!(
        doc.get(&["commented_scope"]),
        Some(Value::Tuple(Tuple::new()))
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
fn errors_for_empty_path_conflicts_and_non_map_root() {
    let el = Element {
        name: Name::bare("icon"),
        placement: Placement::Inline,
        data: Data::default(),
        content: None,
        id: None,
        connects: Vec::new(),
        span: Span::new(0, 5),
    };
    let src = "\
scalar: 1
call: rgb(1, 2, 3)
elem: @icon(flame)
arr: (10, 20)
mixed: (10, b: 20)
";
    let mut doc = Document::parse(src).unwrap();

    assert_eq!(doc.set(&[], int(1)), Err(EditError::EmptyPath));
    assert_eq!(doc.remove(&[]), Err(EditError::EmptyPath));

    for key in ["scalar", "call", "elem", "arr", "mixed"] {
        let err = doc.set(&[key, "sub"], int(2)).unwrap_err();
        assert!(
            matches!(err, EditError::Conflict { ref path, .. } if path == &[key.to_string()]),
            "unexpected error for {key}: {err:?}"
        );
    }

    assert_eq!(doc.apply_value(&int(1)), Err(EditError::NonMapRoot));
    assert_eq!(
        doc.apply_value(&list(vec![int(1), int(2)])),
        Err(EditError::NonMapRoot)
    );
    assert_eq!(
        doc.apply_value(&Value::Tuple(Tuple::from_entries([
            TupleEntry::unnamed(int(1)),
            TupleEntry::named("k", int(2)),
        ]))),
        Err(EditError::NonMapRoot)
    );
    assert_eq!(
        doc.apply_value(&Value::Element(Box::new(el))),
        Err(EditError::NonMapRoot)
    );
}

#[test]
fn apply_value_diffs_minimally_and_preserves_untouched_comments_and_formatting() {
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
"a.tmt": keep-me
tags: (alpha, beta)
nan_val: float(nan) // keep NaN comment
"##;

    let mut doc = Document::parse(src).unwrap();
    let mut target = doc.to_value();

    let root = target.as_tuple_mut().unwrap();
    root.get_mut("book")
        .unwrap()
        .as_tuple_mut()
        .unwrap()
        .set("dest", text("public"));
    let markers = root
        .get_mut("ui")
        .unwrap()
        .as_tuple_mut()
        .unwrap()
        .get_mut("markers")
        .unwrap()
        .as_tuple_mut()
        .unwrap();
    markers.set("color", text("#22c55e"));
    markers.remove("drop");
    markers.set("strikethrough", boolean(false));

    root.get_mut("inline")
        .unwrap()
        .as_tuple_mut()
        .unwrap()
        .set("c", int(3));
    root.set("tags", list(vec![text("alpha"), text("gamma")]));
    root.set("added", map(&[("nested", boolean(true))]));

    doc.apply_value(&target).unwrap();

    // Untouched comments, headers, alignment, and blocks stay byte-identical.
    assert!(doc.as_str().starts_with("::kind(shelf)\n\n// Book metadata -- untouched block below\nbook {\n  title: \"tomet-shelf docs\" // keep this exact comment\n  lang:  en\n  dest:  public\n}\n"));
    assert!(doc.as_str().contains("  color:  #22c55e // will change\n"));
    assert!(!doc.as_str().contains("drop"));
    assert!(doc.as_str().contains("  strikethrough: false\n"));
    assert!(doc.as_str().contains("inline: (a: 1, b: 2, c: 3)\n"));
    assert!(doc.as_str().contains("\"a.tmt\": keep-me\n"));
    assert!(doc.as_str().contains("tags: (alpha, gamma)\n"));
    assert!(
        doc.as_str()
            .contains("nan_val: float(nan) // keep NaN comment\n")
    );
    assert!(doc.as_str().ends_with("added {\n  nested: true\n}\n"));

    // Verify full AST equality (replacing NaN with finite float for PartialEq check).
    let mut check_doc = doc.clone();
    check_doc.set(&["nan_val"], int(0)).unwrap();
    target.as_tuple_mut().unwrap().set("nan_val", int(0));
    assert_eq!(check_doc.to_value(), target);
}

#[test]
fn apply_value_handles_empty_target_and_scope_to_empty_tuple() {
    let src = "\
// header
a {
  // inner comment
  b: 1
}
c {
  d: 2
}
";
    let mut doc = Document::parse(src).unwrap();

    // Setting `c` to empty tuple `()` turns `c { d: 2 }` into `c: ()` instead of pruning `c`.
    let target_with_empty = map(&[
        ("a", map(&[("b", int(1))])),
        ("c", Value::Tuple(Tuple::new())),
    ]);
    doc.apply_value(&target_with_empty).unwrap();
    assert_eq!(doc.to_value(), target_with_empty);
    assert!(doc.as_str().contains("c: ()\n"));

    // Empty target removes all keys (including commented scopes) while keeping header comments.
    let empty_target = Value::Tuple(Tuple::new());
    doc.apply_value(&empty_target).unwrap();
    assert_eq!(doc.to_value(), empty_target);
    assert_eq!(doc.as_str(), "// header\n");
}

#[test]
fn apply_value_replaces_all_keys_inside_scope_without_moving_scope_or_losing_comment() {
    let src = "\
// comment above a
a {
  b: 1
}
other: 2
";
    let mut doc = Document::parse(src).unwrap();
    let target = map(&[("a", map(&[("c", int(2))])), ("other", int(2))]);
    doc.apply_value(&target).unwrap();
    assert_eq!(doc.to_value(), target);
    assert_eq!(
        doc.as_str(),
        "\
// comment above a
a {
  c: 2
}
other: 2
"
    );
}

#[test]
fn remove_ignores_mixed_tuples_and_set_updates_escaped_keys_and_crlf() {
    let src = "mixed: (10, k: 20)\r\n\"a\\\"b\": \"line1\\nline2\" // comment\r\n";
    let mut doc = Document::parse(src).unwrap();
    assert!(!doc.remove(&["mixed", "k"]).unwrap());
    assert_eq!(doc.as_str(), src);

    doc.set(&["a\"b"], text("updated")).unwrap();
    assert_eq!(doc.get(&["a\"b"]), Some(text("updated")));
    assert_eq!(
        doc.as_str(),
        "mixed: (10, k: 20)\r\n\"a\\\"b\": updated // comment\r\n"
    );
}
