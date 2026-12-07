//! The box in the tree: which texts are a type seat (`<$type(args)>`), where it closes, and
//! what it takes. The hole and the name tag are the ast-parser's `slots` and `holes` tests'.

use tomet_cst::{AstNode, CstSlot, CstSlotMark, SyntaxKind as K, SyntaxNode};

use crate::parse_cst;

/// The box nodes of `src`, in document order. Also checks the tree is lossless, which every
/// case here depends on.
fn slots(src: &str) -> Vec<SyntaxNode> {
    let root = parse_cst(src);
    assert_eq!(root.text().to_string(), src, "lossless: {src:?}");
    root.descendants().filter(|n| n.kind() == K::SLOT).collect()
}

/// The text of the type slots of `src`.
fn type_slots(src: &str) -> Vec<String> {
    slots(src)
        .into_iter()
        .filter(|n| CstSlot::cast(n.clone()).unwrap().mark() == CstSlotMark::TypeSlot)
        .map(|n| n.text().to_string())
        .collect()
}

/// The kinds of the tokens and nodes directly in `node`, in order.
fn parts(node: &SyntaxNode) -> Vec<K> {
    node.children_with_tokens().map(|e| e.kind()).collect()
}

#[test]
fn a_type_seat_is_the_mark_a_name_and_optional_arguments() {
    let cases = [
        ("<$uuid>", vec![K::LT, K::DOLLAR, K::NAME, K::GT]),
        ("<$uuid()>", vec![K::LT, K::DOLLAR, K::NAME, K::ARGS, K::GT]),
        (
            "<$date(default: auto)>",
            vec![K::LT, K::DOLLAR, K::NAME, K::ARGS, K::GT],
        ),
        (
            "<$list(string, length: 6)>",
            vec![K::LT, K::DOLLAR, K::NAME, K::ARGS, K::GT],
        ),
        (
            r#"<$nanoid(length: 8, prefix: "note-", default: auto)>"#,
            vec![K::LT, K::DOLLAR, K::NAME, K::ARGS, K::GT],
        ),
        // A name has digits, `_` and `-`, and starts with a letter or `_`.
        ("<$_a-b_2>", vec![K::LT, K::DOLLAR, K::NAME, K::GT]),
        // A dotted name (`ns.name`) is a namespaced type or constructor.
        ("<$catasto.git>", vec![K::LT, K::DOLLAR, K::NAME, K::GT]),
        (
            "<$catasto.git(optional: true)>",
            vec![K::LT, K::DOLLAR, K::NAME, K::ARGS, K::GT],
        ),
    ];
    for (src, expected) in cases {
        let found = slots(src);
        assert_eq!(found.len(), 1, "one box in {src:?}");
        assert_eq!(found[0].text().to_string(), src);
        assert_eq!(parts(&found[0]), expected, "{src:?}");
        assert_eq!(
            CstSlot::cast(found[0].clone()).unwrap().mark(),
            CstSlotMark::TypeSlot
        );
    }
}

#[test]
fn the_mark_tells_the_three_slots_apart() {
    let marks: Vec<CstSlotMark> = slots("<PATH> <?int> <$int>")
        .into_iter()
        .map(|n| CstSlot::cast(n).unwrap().mark())
        .collect();
    assert_eq!(
        marks,
        [CstSlotMark::Label, CstSlotMark::Hole, CstSlotMark::TypeSlot]
    );
}

#[test]
fn a_type_slot_is_a_nexus_of_the_tree_and_a_label_is_not() {
    // As a block, alone on its line.
    let root = parse_cst("<$uuid>\n");
    let [nexus] = root.children().collect::<Vec<_>>().try_into().unwrap();
    assert_eq!(nexus.kind(), K::BLOCK_NEXUS);
    assert_eq!(
        nexus.children().map(|n| n.kind()).collect::<Vec<_>>(),
        [K::SLOT]
    );

    // In running text.
    let root = parse_cst("id <$uuid> and <PATH>\n");
    let para = root
        .descendants()
        .find(|n| n.kind() == K::PARAGRAPH)
        .unwrap();
    let kinds: Vec<K> = para.children().map(|n| n.kind()).collect();
    assert_eq!(kinds, [K::INLINE_NEXUS, K::SLOT], "a label stands bare");

    // As a value.
    let root = parse_cst("@a(<$date>)\n");
    let args = root.descendants().find(|n| n.kind() == K::ARGS).unwrap();
    let item = args.children().next().unwrap();
    assert_eq!(item.kind(), K::POSITIONAL_ENTRY);
    let nexus = item.children().next().unwrap();
    assert_eq!(nexus.kind(), K::INLINE_NEXUS);
    assert_eq!(type_slots("@a(k: <$uuid>)\n"), ["<$uuid>"]);
}

#[test]
fn a_type_slot_closes_at_the_first_closer_outside_parentheses_and_strings() {
    for src in [
        "<$list(string, length: 6)>",
        "<$list(list(string), length: 6)>",
        // A `>` inside the arguments closes nothing, nested or in a string.
        "<$x(a > b)>",
        "<$x((a > b), c)>",
        r#"<$nanoid(prefix: ">")>"#,
        r#"<$nanoid(prefix: ")>")>"#,
        // A `)` or a `(` in a string neither closes nor opens.
        r#"<$x(")")>"#,
        r#"<$x("(")>"#,
        // The arguments may run over lines.
        "<$list(\n  string,\n  length: 6\n)>",
    ] {
        assert_eq!(type_slots(src), [src], "one type slot in {src:?}");
    }
    // The first `>` outside them ends the slot: the rest is text.
    assert_eq!(type_slots("<$x>y>"), ["<$x>"]);
    assert_eq!(type_slots("<$x(a)> > <$y>"), ["<$x(a)>", "<$y>"]);
}

#[test]
fn what_is_not_a_type_slot_is_no_slot() {
    for src in [
        // No name, or not a name.
        "<$>",
        "<$ x>",
        "<$5>",
        "<$-x>",
        "<$(x)>",
        "<$é>",
        "<$x::y>",
        // Not tight, or not closed.
        "<$x >",
        "<$x",
        "<$x\n>",
        "<$x(a) >",
        // A type slot takes no `{meta}`, no `[content]`, no `#(id)`, and one `(args)`.
        "<$x{a: 1}>",
        "<$x[t]>",
        "<$x#(id)>",
        "<$x(a)(b)>",
        "<$x(a){b}>",
        "a <$ b",
        // Escaped.
        "\\<$x>",
    ] {
        assert_eq!(
            type_slots(src),
            Vec::<String>::new(),
            "no type slot in {src:?}"
        );
        assert_eq!(slots(src).len(), 0, "no slot at all in {src:?}");
    }
}

/// A `(` that does not close is no type slot, and not text either: `$x(` is read as the head of an
/// expression that never closes, which `parse_file` refuses (`tomet-ast-parser`'s tests).
#[test]
fn an_unclosed_paren_is_no_type_slot_and_the_rest_reads_as_an_expr() {
    for src in ["<$x(a>", "<$x(", "<$x(\"a>", "x <$x(a> y"] {
        assert_eq!(slots(src).len(), 0, "no slot in {src:?}");
        let root = parse_cst(src);
        // The `<` is text; what follows it is an `EXPR` with its `(` open.
        let expr = root
            .descendants()
            .find(|n| n.kind() == K::EXPR)
            .unwrap_or_else(|| panic!("an EXPR node in {src:?}"));
        assert_eq!(expr.text().to_string().chars().next(), Some('$'), "{src:?}");
        let args = expr
            .children()
            .find(|n| n.kind() == K::ARGS)
            .unwrap_or_else(|| panic!("an argument group in {src:?}"));
        assert!(
            args.children_with_tokens().all(|e| e.kind() != K::R_PAREN),
            "the `(` of {src:?} is never closed"
        );
    }
}

#[test]
fn a_type_slot_takes_no_content() {
    // A hole takes the `[content]` after its `>`; a type slot's `>` ends it.
    let found = slots("<?x>[t]");
    assert_eq!(found[0].text().to_string(), "<?x>[t]");

    for src in ["<$x>[t]\n", "a <$x>[t]\n"] {
        assert_eq!(type_slots(src), ["<$x>"], "{src:?}");
        let root = parse_cst(src);
        assert!(
            root.descendants().all(|n| n.kind() != K::CONTENT),
            "no content in {src:?}"
        );
    }
    // Alone on its line with text after it, the type slot starts a paragraph.
    let root = parse_cst("<$x>[t]\n");
    assert_eq!(
        root.children().map(|n| n.kind()).collect::<Vec<_>>(),
        [K::PARAGRAPH]
    );
}

#[test]
fn the_arguments_of_a_type_slot_are_structured_entries() {
    // The `(args)` is read as arguments, so the entries are structured.
    let found = slots("<$nanoid(length: 8, prefix: \"note-\")>");
    let args = found[0].children().find(|n| n.kind() == K::ARGS).unwrap();
    let entries: Vec<String> = args
        .children()
        .filter(|n| n.kind() == K::NAMED_ENTRY)
        .map(|n| n.text().to_string())
        .collect();
    assert_eq!(entries, ["length: 8", "prefix: \"note-\""]);
}

#[test]
fn type_slot_in_map_key_position_is_parsed_as_named_entry() {
    let root = crate::parse_cst_value("<$string>: <$int>\n");
    let entries: Vec<_> = root
        .children()
        .filter(|n| n.kind() == K::NAMED_ENTRY)
        .collect();
    assert_eq!(entries.len(), 1);
    let key_slot = entries[0].children().next().unwrap();
    assert_eq!(key_slot.kind(), K::SLOT);
    assert_eq!(key_slot.text().to_string(), "<$string>");

    // A type slot in value position (no colon) stays a POSITIONAL_ENTRY, not a NAMED_ENTRY.
    let seq_root = crate::parse_cst_value("<$string>\n");
    assert_eq!(
        seq_root
            .children()
            .filter(|n| n.kind() == K::NAMED_ENTRY)
            .count(),
        0
    );
    assert_eq!(
        seq_root
            .children()
            .filter(|n| n.kind() == K::POSITIONAL_ENTRY)
            .count(),
        1
    );
}
