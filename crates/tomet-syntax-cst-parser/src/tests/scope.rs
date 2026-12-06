//! CST structure and lossless round-trip tests for cotomet `SCOPE` (`name { ... }`) nodes.

use tomet_cst::{AstNode, CstRoot, CstScope, SyntaxKind as K, SyntaxNode};

fn kinds(node: &SyntaxNode) -> Vec<K> {
    node.children().map(|n| n.kind()).collect()
}

fn scope_texts(src: &str) -> Vec<String> {
    let root = crate::parse_cst_value(src);
    assert_eq!(root.text().to_string(), src, "lossless: {src:?}");
    root.descendants()
        .filter(|n| n.kind() == K::SCOPE)
        .map(|n| n.text().to_string())
        .collect()
}

#[test]
fn parses_basic_dotted_quoted_empty_and_nested_scopes() {
    let src = "\
book {
  title: \"tomet-shelf docs\"
  lang: en
}
ui.markers {
  enable: true
}
\"a/b\" {
  c: 1
}
empty {}
comment_only {
  // note
}
outer {
  inner {
    k: 1
  }
}
";
    let root = crate::parse_cst_value(src);
    assert_eq!(root.text().to_string(), src);
    assert_eq!(
        kinds(&root),
        [K::SCOPE, K::SCOPE, K::SCOPE, K::SCOPE, K::SCOPE, K::SCOPE]
    );
    assert_eq!(
        root.descendants().filter(|n| n.kind() == K::ERROR).count(),
        0
    );

    let cst_root = CstRoot::cast(root).unwrap();
    let scopes: Vec<CstScope> = cst_root
        .syntax()
        .children()
        .filter_map(CstScope::cast)
        .collect();
    assert_eq!(scopes.len(), 6);
    assert_eq!(scopes[0].name().as_deref(), Some("book"));
    assert_eq!(scopes[0].entries().count(), 2);
    assert_eq!(scopes[1].name().as_deref(), Some("ui.markers"));
    assert_eq!(scopes[2].name().as_deref(), Some("\"a/b\""));
    assert_eq!(scopes[3].name().as_deref(), Some("empty"));
    assert_eq!(scopes[3].entries().count(), 0);
    assert_eq!(scopes[4].name().as_deref(), Some("comment_only"));
    assert_eq!(scopes[4].entries().count(), 0);
    assert_eq!(scopes[5].name().as_deref(), Some("outer"));
    let inner: Vec<CstScope> = scopes[5].scopes().collect();
    assert_eq!(inner.len(), 1);
    assert_eq!(inner[0].name().as_deref(), Some("inner"));
    assert_eq!(inner[0].entries().count(), 1);
}

#[test]
fn colon_before_brace_is_not_a_scope_and_wraps_brace_in_error() {
    let src = "book: {\n  title: \"a\"\n}\n";
    let root = crate::parse_cst_value(src);
    assert_eq!(root.text().to_string(), src);
    assert_eq!(kinds(&root), [K::MAP_ENTRY]);
    assert_eq!(
        root.descendants().filter(|n| n.kind() == K::SCOPE).count(),
        0
    );
    assert_eq!(
        root.descendants().filter(|n| n.kind() == K::ERROR).count(),
        1
    );
}

#[test]
fn scopes_are_never_parsed_inside_parentheses() {
    for src in [
        "custom: ({ a: 1 })\n",
        "custom: (k: { a: 1 })\n",
        "custom: (book { title: \"a\" })\n",
        "custom: (\"a/b\" { c: 1 })\n",
        "call(book { title: \"a\" })\n",
        "call({ a: 1 })\n",
    ] {
        let root = crate::parse_cst_value(src);
        assert_eq!(root.text().to_string(), src, "lossless: {src:?}");
        assert_eq!(
            root.descendants().filter(|n| n.kind() == K::SCOPE).count(),
            0,
            "{src:?} must not produce SCOPE inside (...)"
        );
        assert!(
            root.descendants().any(|n| n.kind() == K::ERROR),
            "{src:?} must produce ERROR inside (...)"
        );
    }
}

#[test]
fn interp_gate_after_ident_is_not_a_scope() {
    let src = "book {$ x }\n";
    assert!(scope_texts(src).is_empty());
}

#[test]
fn unclosed_scope_remains_lossless() {
    for src in [
        "book {\n  title: \"a\"\n",
        "book {",
        "book {\n  nested {\n    x: 1\n  }\n",
        "custom: (book {\n  title: \"a\"\n",
    ] {
        let root = crate::parse_cst_value(src);
        assert_eq!(root.text().to_string(), src, "lossless: {src:?}");
    }
}

#[test]
fn tmt_parse_cst_is_untouched_for_braces() {
    for src in [
        "book { title: \"a\" }\n",
        "@memo(a: x {y})\n",
        "@memo(){ a: 1 }\n",
        "::meta(a: 1){ b: 2 }\n",
    ] {
        let root = crate::parse_cst(src);
        assert_eq!(root.text().to_string(), src);
        assert_eq!(
            root.descendants().filter(|n| n.kind() == K::SCOPE).count(),
            0,
            "{src:?} in .tmt must not emit SCOPE"
        );
    }
}
