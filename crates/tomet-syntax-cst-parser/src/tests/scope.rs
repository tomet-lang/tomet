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
    assert_eq!(kinds(&root), [K::NAMED_ENTRY]);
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
fn named_scopes_are_parsed_inside_parentheses_while_anonymous_braces_are_errors() {
    for src in [
        "custom: (book { title: \"a\" })\n",
        "custom: (\"a/b\" { c: 1 })\n",
        "call(book { title: \"a\" })\n",
        "::constructor(git { args.url { type: string } })\n",
    ] {
        let root = crate::parse_cst_data_file(src);
        assert_eq!(root.text().to_string(), src, "lossless: {src:?}");
        assert!(
            root.descendants().any(|n| n.kind() == K::SCOPE),
            "{src:?} should emit SCOPE inside (...)"
        );
        assert_eq!(
            root.descendants().filter(|n| n.kind() == K::ERROR).count(),
            0,
            "{src:?} must not emit ERROR"
        );
    }

    for src in [
        "custom: ({ a: 1 })\n",
        "custom: (k: { a: 1 })\n",
        "call({ a: 1 })\n",
        "icon({ color: \"#f97316\" })\n",
        "::constructor({ a: 1 })\n",
        "book: { title: \"a\" } extra\n",
    ] {
        let root = crate::parse_cst_data_file(src);
        assert_eq!(root.text().to_string(), src, "lossless: {src:?}");
        assert_eq!(
            root.descendants().filter(|n| n.kind() == K::SCOPE).count(),
            0,
            "{src:?} must not produce SCOPE for anonymous braces"
        );
        assert!(
            root.descendants().any(|n| n.kind() == K::ERROR),
            "{src:?} must produce ERROR for anonymous braces"
        );
    }

    for src in [
        "@elem({ color: \"#f97316\" })\n",
        "@elem(){ { color: \"#f97316\" } }\n",
    ] {
        let root = crate::parse_cst(src);
        assert_eq!(root.text().to_string(), src, "lossless: {src:?}");
        assert_eq!(
            root.descendants().filter(|n| n.kind() == K::SCOPE).count(),
            0,
            "{src:?} must not produce SCOPE"
        );
        assert!(
            root.descendants().any(|n| n.kind() == K::ERROR),
            "{src:?} must produce ERROR"
        );
    }
}

#[test]
fn interp_gate_after_ident_is_not_a_scope() {
    for src in [
        "book {$ x }\n",
        "custom: (book {$ x })\n",
        "custom: ({$ x })\n",
    ] {
        assert!(scope_texts(src).is_empty(), "{src:?}");
    }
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
fn tmt_parse_cst_ignores_paragraph_braces_and_allows_scopes_in_groups() {
    for src in [
        "book { title: \"a\" }\n",
        "@memo(a: x {y})\n",
        "@memo(){ a: 1 }\n",
        "::meta(a: 1){ b: 2 }\n",
        "@memo(){ a {$ x } }\n",
        "@memo(a {$ x })\n",
        "@memo({$ x })\n",
    ] {
        let root = crate::parse_cst(src);
        assert_eq!(root.text().to_string(), src);
        assert_eq!(
            root.descendants().filter(|n| n.kind() == K::SCOPE).count(),
            0,
            "{src:?} in .tmt must not emit SCOPE"
        );
    }

    for src in [
        "==[ H ]{ ui { theme: dark } }\n",
        "= H { ui { theme: dark } }\n",
        "- item { ui { theme: dark } }\n",
        "@memo(git { url: \"x\" }){ ui { theme: dark } }\n",
        "@elem(){ @child(){ ui { a: 1 } } }\n",
    ] {
        let root = crate::parse_cst(src);
        assert_eq!(root.text().to_string(), src, "lossless: {src:?}");
        assert!(
            root.descendants().any(|n| n.kind() == K::SCOPE),
            "{src:?} in .tmt group should emit SCOPE"
        );
    }
}

#[test]
fn data_file_parses_declarations_and_scopes_losslessly_in_one_pass() {
    let src = "\
// leading comment
::kind(catalog, 2) // trailing comment
  ::use(deck)

::config(format: json){ strict: true }

\"a/b\": 1
book {
  title: \"tomet-shelf docs\"
  nested {
    flag: true
  }
}
";
    let root = crate::parse_cst_data_file(src);
    assert_eq!(root.text().to_string(), src);
    assert_eq!(
        kinds(&root),
        [
            K::BLOCK_NEXUS,
            K::BLOCK_NEXUS,
            K::BLOCK_NEXUS,
            K::NAMED_ENTRY,
            K::SCOPE,
        ]
    );
    assert_eq!(
        root.descendants().filter(|n| n.kind() == K::ERROR).count(),
        0
    );
}

#[test]
fn data_file_handles_empty_comment_only_and_multiline_strings_with_colons() {
    for src in [
        "",
        "   \n\t\n",
        "// only a comment\n\n// another\n",
        "::kind(x)\nmulti: \"first line\n::not_a_decl(1)\nlast line\"\n",
    ] {
        let root = crate::parse_cst_data_file(src);
        assert_eq!(root.text().to_string(), src, "lossless: {src:?}");
    }

    let multi = "::kind(x)\nmulti: \"first line\n::not_a_decl(1)\nlast line\"\n";
    let root = crate::parse_cst_data_file(multi);
    assert_eq!(kinds(&root), [K::BLOCK_NEXUS, K::NAMED_ENTRY]);

    assert!(kinds(&crate::parse_cst_data_file("")).is_empty());
    assert!(kinds(&crate::parse_cst_data_file("// only a comment\n")).is_empty());
}

#[test]
fn data_file_keeps_misplaced_declarations_and_trailing_junk_for_lowering() {
    let after_entry = "a: 1\n::kind(x)\n";
    let root = crate::parse_cst_data_file(after_entry);
    assert_eq!(root.text().to_string(), after_entry);
    assert_eq!(kinds(&root), [K::NAMED_ENTRY, K::BLOCK_NEXUS]);

    let after_scope = "book {\n  title: \"a\"\n}\n  ::kind(shelf)\n";
    let root = crate::parse_cst_data_file(after_scope);
    assert_eq!(root.text().to_string(), after_scope);
    assert_eq!(kinds(&root), [K::SCOPE, K::BLOCK_NEXUS]);

    let trailing = "::kind(x) trailing\na: 1\n";
    let root = crate::parse_cst_data_file(trailing);
    assert_eq!(root.text().to_string(), trailing);
    assert_eq!(kinds(&root), [K::BLOCK_NEXUS, K::ERROR, K::NAMED_ENTRY]);

    let in_scope = "book {\n  ::kind(x)\n}\n";
    let root = crate::parse_cst_data_file(in_scope);
    assert_eq!(root.text().to_string(), in_scope);
    assert_eq!(kinds(&root), [K::SCOPE]);
    let scope = root.children().find(|n| n.kind() == K::SCOPE).unwrap();
    assert_eq!(kinds(&scope), [K::POSITIONAL_ENTRY]);
}
