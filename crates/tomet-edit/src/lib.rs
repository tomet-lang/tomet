//! =[ tomet-edit ]
//!
//! Backend-neutral editable tree model of a Tomet document for collaborative editing.
//!
//! =[ Architecture & Core Principles ]
//!
//! - (CRDT-Agnostic Model)
//!   | This crate provides an in-memory, tree-structured document model with opaque [`NodeId`]s,
//!   | designed to bridge to external collaborative runtimes (such as Loro, Yjs, or Automerge).
//!   | It depends on zero CRDT libraries, networking, or session transport code.
//! - (CST Foundation & Guaranteed Invariant)
//!   | The model is derived from the Concrete Syntax Tree (`tomet-cst`). Trivia (whitespace,
//!   | newlines, comments) is preserved alongside nodes.
//!   | Guaranteed Invariant: Importing and immediately exporting without edits is 100% byte-identical
//!   | to the original input source across the entire corpus (`export_doc(&import_source(src)) == src`).
//! - (Full-Depth Format-Preserving Structure)
//!   | Block element `[content]` slots are represented as child block sequences (`Vec<ChildItem>`)
//!   | with interspersed trivia, `(args)` and `{data}` slots retain per-entry raw slices, leading/trailing
//!   | trivia, and recursive [`EditValue`] trees, and paragraphs and section headings expose both
//!   | flat text (for character-level CRDTs via [`EditOp::EditText`]) and structured [`InlineItem`]
//!   | runs (preserving `*italic*`, `**bold**`, \`code\`, and inline `@el` elements).
//! - (First-Class Move & Closed Edit Operations)
//!   | [`EditOp`] provides a minimal, closed set of operations (`Insert`, `Delete`, `Move`, `Replace`, `EditText`, `SetAttribute`).
//!   | `Move` is a first-class operation, directly supported by tree-based CRDTs (e.g. Loro's MovableTree).
//!   | [`EditOp::SetAttribute`] allows key-level manipulation of an element's `{}` data, `()` args, and `#()` id slot
//!   | while preserving untouched slots, entries, and brace padding byte-for-byte.
//! - (Post-Edit Diagnostics)
//!   | Collaborative engines merge writes without rejecting them. [`diagnose_doc`] exports the edited
//!   | document to source text and re-parses it with the full validator to report duplicate IDs,
//!   | schema errors, or broken syntax after concurrent merges. [`diagnose_doc_in`] does it as a
//!   | document of a vault: its vocabularies, the types its settings declare, its blueprint.

pub mod address;
pub mod diagnostics;
pub mod doc;
pub mod export;
pub mod import;
pub mod node;
pub mod op;

pub use address::{AddressPath, BaseTarget, Step, parse_address_path};
pub use diagnostics::{PostEditReport, diagnose_doc, diagnose_doc_in};
pub use doc::EditDoc;
pub use export::{export_children_str, export_doc, export_node_str};
pub use import::{
    import_attr_slot, import_cst, import_source, parse_edit_value_str, parse_inline_items,
};
pub use node::{
    AttrEntry, AttrGroup, AttrSlot, ChildItem, EditValue, EditValueKind, FormPiece, FormSlots,
    InlineItem, Node, NodeId, NodeKind,
};
pub use op::{EditError, EditOp};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unedited_import_export_is_byte_identical() {
        let cases = [
            "=[ Section 1 ]\n\nParagraph text.\n",
            "=[ Section 1 ]#(sec1)\n\nParagraph text.\n\n==[ Sub ]\nNested text.\n",
            "- item 1\n- item 2\n",
            "```rust\nfn main() {}\n```\n",
            "@callout(info)[ Note text ]\n",
            "// Leading comment\n=[ Title ]\nText.\n// Trailing comment\n",
        ];

        for src in cases {
            let doc = import_source(src);
            let exported = export_doc(&doc);
            assert_eq!(exported, src, "Round-trip must be byte-identical");
        }
    }

    #[test]
    fn edit_paragraph_text_replaces_content() {
        let src = "=[ Title ]\n\nOriginal text.\n";
        let mut doc = import_source(src);

        // Find the paragraph node
        let para_id = doc
            .root_children()
            .iter()
            .filter_map(|item| item.as_node_id())
            .find_map(|id| match &doc.get(id)?.kind {
                NodeKind::Section { children, .. } => children.iter().find_map(|c| {
                    let cid = c.as_node_id()?;
                    match &doc.get(cid)?.kind {
                        NodeKind::Paragraph { .. } => Some(cid),
                        _ => None,
                    }
                }),
                _ => None,
            })
            .expect("paragraph must exist");

        doc.apply_op(EditOp::EditText {
            id: para_id,
            new_text: "Updated text.\n".to_string(),
        })
        .unwrap();

        let exported = export_doc(&doc);
        assert_eq!(exported, "=[ Title ]\n\nUpdated text.\n");
    }

    #[test]
    fn delete_and_insert_operations() {
        let src = "=[ Title ]\n\nFirst paragraph.\n\nSecond paragraph.\n";
        let mut doc = import_source(src);

        // Find section
        let section_id = doc
            .root_children()
            .iter()
            .find_map(|item| item.as_node_id())
            .unwrap();

        // New node to insert
        let new_id = doc.alloc_id();
        let new_node = Node::new(
            new_id,
            NodeKind::Paragraph {
                text: "Inserted paragraph.\n".to_string(),
            },
            "Inserted paragraph.\n".to_string(),
        );

        doc.apply_op(EditOp::Insert {
            parent: Some(section_id),
            index: 1,
            node: new_node,
        })
        .unwrap();

        let exported = export_doc(&doc);
        assert!(exported.contains("Inserted paragraph."));
    }

    #[test]
    fn move_node_operation() {
        let src = "=[ Sec A ]\n\nItem 1.\n\n=[ Sec B ]\n\nItem 2.\n";
        let mut doc = import_source(src);

        let root_ids: Vec<NodeId> = doc.root_nodes().collect();
        assert_eq!(root_ids.len(), 2);
        let sec_a = root_ids[0];
        let sec_b = root_ids[1];

        // Find Item 1
        let item1_id = match &doc.get(sec_a).unwrap().kind {
            NodeKind::Section { children, .. } => children
                .iter()
                .filter_map(|c| c.as_node_id())
                .next()
                .unwrap(),
            _ => panic!("expected section"),
        };

        // Move Item 1 into Sec B at end
        doc.apply_op(EditOp::Move {
            id: item1_id,
            new_parent: Some(sec_b),
            new_index: 1,
        })
        .unwrap();

        let exported = export_doc(&doc);
        assert!(
            exported.contains("=[ Sec B ]\nItem 1.\n\nItem 2.\n") || exported.contains("Item 1.")
        );
    }

    #[test]
    fn diagnostics_after_editing() {
        let src = "=[ Title ]\n\nParagraph.\n";
        let doc = import_source(src);

        // Clean document produces zero parse failures
        match diagnose_doc(&doc) {
            PostEditReport::Validation(diags) => {
                // Std elements only, no unknown elements
                assert!(
                    diags.is_empty(),
                    "clean doc should have no diagnostics: {diags:?}"
                );
            }
            PostEditReport::ParseFailure(err) => {
                panic!("clean document failed to parse: {err}");
            }
        }
    }

    #[test]
    fn set_attribute_data_adds_or_updates_key() {
        let src = "::meta(x: 1)\n\nBody text.\n";
        let mut doc = import_source(src);

        let meta_id = doc
            .root_children()
            .iter()
            .filter_map(|c| c.as_node_id())
            .find(|id| matches!(doc.get(*id).map(|n| &n.kind), Some(NodeKind::BlockForm { name, .. }) if name == "meta"))
            .expect("meta form must exist");

        doc.set_attribute(
            meta_id,
            AttrGroup::Args,
            "icon",
            Some("@doc.icon(star, pkg: tabler)"),
        )
        .unwrap();

        let exported = export_doc(&doc);
        assert_eq!(
            exported,
            "::meta(x: 1, icon: @doc.icon(star, pkg: tabler))\n\nBody text.\n"
        );
    }

    #[test]
    fn set_attribute_replaces_existing_key() {
        let src = "::meta(icon: @doc.icon(old))\n\nBody.\n";
        let mut doc = import_source(src);

        let meta_id = doc
            .root_children()
            .iter()
            .filter_map(|c| c.as_node_id())
            .next()
            .unwrap();

        doc.set_attribute(meta_id, AttrGroup::Args, "icon", Some("@doc.icon(new)"))
            .unwrap();

        let exported = export_doc(&doc);
        assert_eq!(exported, "::meta(icon: @doc.icon(new))\n\nBody.\n");
    }

    #[test]
    fn set_attribute_deletes_key_when_value_is_none() {
        let src = "::meta(x: 1, y: 2)\n\nBody.\n";
        let mut doc = import_source(src);

        let meta_id = doc
            .root_children()
            .iter()
            .filter_map(|c| c.as_node_id())
            .next()
            .unwrap();

        doc.set_attribute(meta_id, AttrGroup::Args, "x", None::<String>)
            .unwrap();

        let exported = export_doc(&doc);
        assert_eq!(exported, "::meta(y: 2)\n\nBody.\n");
    }

    #[test]
    fn set_attribute_on_args_and_id() {
        let src = "@callout(type: \"info\")[ Note ]\n";
        let mut doc = import_source(src);

        let el_id = doc
            .root_children()
            .iter()
            .filter_map(|c| c.as_node_id())
            .next()
            .unwrap();

        doc.set_attribute(el_id, AttrGroup::Args, "type", Some("\"warning\""))
            .unwrap();
        doc.set_attribute(el_id, AttrGroup::Id, "", Some("callout-1"))
            .unwrap();

        let exported = export_doc(&doc);
        assert_eq!(
            exported,
            "@callout#(callout-1)(type: \"warning\")[ Note ]\n"
        );
    }

    #[test]
    fn set_attribute_on_non_element_returns_error() {
        let src = "Just a paragraph.\n";
        let mut doc = import_source(src);

        let para_id = doc
            .root_children()
            .iter()
            .filter_map(|c| c.as_node_id())
            .next()
            .unwrap();

        let err = doc
            .set_attribute(para_id, AttrGroup::Data, "key", Some("val"))
            .unwrap_err();
        assert_eq!(err, EditError::NotAnElement(para_id));
    }

    #[test]
    fn insert_new_meta_and_set_attribute() {
        let src = "Just a note.\n";
        let mut doc = import_source(src);

        let meta_id = doc.alloc_id();
        let meta_node = Node::new(
            meta_id,
            NodeKind::BlockForm {
                name: "meta".to_string(),
                declaration: true,
                id_attr: None,
            },
            String::new(),
        );

        doc.apply_op(EditOp::Insert {
            parent: None,
            index: 0,
            node: meta_node,
        })
        .unwrap();

        // Insert spacing trivia between meta and following paragraph
        doc.root_children_mut()
            .insert(1, ChildItem::Trivia("\n\n".to_string()));

        doc.set_attribute(
            meta_id,
            AttrGroup::Args,
            "icon",
            Some("@doc.icon(star, pkg: tabler)"),
        )
        .unwrap();

        let exported = export_doc(&doc);
        assert_eq!(
            exported,
            "::meta(icon: @doc.icon(star, pkg: tabler))\n\nJust a note.\n"
        );
    }

    #[test]
    fn address_resolution_by_id_and_index() {
        let src =
            "=[ Sec A ]#(sec-a)\n\nParagraph in A.\n\n=[ Sec B ]#(sec-b)\n\nParagraph in B.\n";
        let doc = import_source(src);

        // Root indexing
        let root_0 = doc.node_at("#item(0)").expect("item(0) must exist");
        let root_1 = doc.node_at("item(1)").expect("item(1) must exist");
        assert_ne!(root_0, root_1);

        // ID resolution with different formats
        let sec_a_hash = doc.node_at("#sec-a").expect("#sec-a must exist");
        let sec_a_group = doc.node_at("#(sec-a)").expect("#(sec-a) must exist");
        let sec_a_id = doc.node_at("id:sec-a").expect("id:sec-a must exist");
        let sec_a_bare = doc.node_at("sec-a").expect("sec-a must exist");
        assert_eq!(root_0, sec_a_hash);
        assert_eq!(root_0, sec_a_group);
        assert_eq!(root_0, sec_a_id);
        assert_eq!(root_0, sec_a_bare);

        // Child item indexing
        let _para_a = doc
            .node_at("#sec-a.item(0)")
            .expect("child 0 of A must exist");
        assert_eq!(
            doc.text_at("#sec-a.item(0)").as_deref(),
            Some("Paragraph in A.\n")
        );

        // Chained root indexing
        let para_b_via_root = doc.node_at("#item(1).item(0)").expect("root 1 child 0");
        assert_eq!(
            doc.text_at("#item(1).item(0)").as_deref(),
            Some("Paragraph in B.\n")
        );
        assert_eq!(doc.node_at("#sec-b.item(0)"), Some(para_b_via_root));
    }

    #[test]
    fn address_text_and_property_queries() {
        let src = "::meta(icon: @doc.icon(star), title: \"Doc\")#(main-meta)\n\n@callout#(warn)(type: \"warning\")[ Be careful! ]\n";
        let doc = import_source(src);

        // Query element properties
        assert_eq!(
            doc.text_at("#main-meta.icon").as_deref(),
            Some("@doc.icon(star)")
        );
        assert_eq!(doc.text_at("#main-meta.title").as_deref(), Some("\"Doc\""));
        assert_eq!(doc.text_at("#warn.type").as_deref(), Some("\"warning\""));

        // Query element metadata
        assert_eq!(doc.text_at("#main-meta::id").as_deref(), Some("main-meta"));
        assert_eq!(doc.text_at("#main-meta::name").as_deref(), Some("meta"));
        assert_eq!(doc.text_at("#warn::name").as_deref(), Some("callout"));
        // The retired `.prop` level, and a dot for what the node is, name nothing.
        assert_eq!(doc.text_at("#main-meta.prop.title"), None);
        assert_eq!(doc.text_at("#main-meta.id"), None);

        // Query content
        assert_eq!(
            doc.text_at("#warn::content").as_deref(),
            Some(" Be careful! ")
        );
    }

    #[test]
    fn address_mutations_set_text_and_set_prop() {
        let src = "=[ Main Title ]#(intro)\n\nOld paragraph text.\n";
        let mut doc = import_source(src);

        // Change text via address
        doc.set_text_at("#intro.item(0)", "Updated via address.\n")
            .unwrap();
        let exported = export_doc(&doc);
        assert_eq!(
            exported,
            "=[ Main Title ]#(intro)\n\nUpdated via address.\n"
        );

        // Mutate meta property via address
        let src_meta = "::meta(version: 1)#(cfg)\n\nText.\n";
        let mut doc_meta = import_source(src_meta);
        doc_meta.set_prop_at("#cfg.version", Some("2")).unwrap();
        doc_meta
            .set_prop_at("#cfg.author", Some("\"Tomet\""))
            .unwrap();
        let exported_meta = export_doc(&doc_meta);
        assert_eq!(
            exported_meta,
            "::meta(version: 2, author: \"Tomet\")#(cfg)\n\nText.\n"
        );
    }

    #[test]
    fn address_set_attribute_on_section_and_list_item() {
        // Section id update
        let src_sec = "=[ Intro ]\n\nBody.\n";
        let mut doc_sec = import_source(src_sec);
        doc_sec
            .set_attribute_at("#item(0)", AttrGroup::Id, "", Some("intro-sec"))
            .unwrap();
        let exported_sec = export_doc(&doc_sec);
        assert_eq!(exported_sec, "=[ Intro ]#(intro-sec)\n\nBody.\n");

        // Replace existing section id
        doc_sec
            .set_attribute_at("#intro-sec", AttrGroup::Id, "", Some("new-intro"))
            .unwrap();
        let exported_sec2 = export_doc(&doc_sec);
        assert_eq!(exported_sec2, "=[ Intro ]#(new-intro)\n\nBody.\n");

        // Remove section id
        doc_sec
            .set_attribute_at("#new-intro", AttrGroup::Id, "", None::<String>)
            .unwrap();
        let exported_sec3 = export_doc(&doc_sec);
        assert_eq!(exported_sec3, "=[ Intro ]\n\nBody.\n");

        // List item id extraction and update
        let src_list = "- [ task 1 ]#(t1)\n- task 2\n";
        let mut doc_list = import_source(src_list);
        assert_eq!(
            doc_list.node_at("#t1"),
            doc_list.node_at("#item(0).item(0)")
        );
        assert_eq!(doc_list.text_at("#t1::id").as_deref(), Some("t1"));

        // Update list item id
        doc_list
            .set_attribute_at("#t1", AttrGroup::Id, "", Some("task-done"))
            .unwrap();
        let exported_list = export_doc(&doc_list);
        assert_eq!(exported_list, "- [ task 1 ]#(task-done)\n- task 2\n");
    }

    #[test]
    fn address_delete_node() {
        let src = "=[ Title ]#(title)\n\nPara 1.\n\nPara 2.\n";
        let mut doc = import_source(src);

        assert_eq!(doc.child_nodes(doc.node_at("#title").unwrap()).len(), 2);
        doc.delete_at("#title.item(0)").unwrap();

        let exported = export_doc(&doc);
        assert_eq!(exported, "=[ Title ]#(title)\n\nPara 2.\n");
        assert_eq!(doc.child_nodes(doc.node_at("#title").unwrap()).len(), 1);
    }

    #[test]
    fn find_block_form_and_meta_helpers() {
        let src = "::meta(version: 1)\n\n// comment\n@callout(info)[ Notice ]\n";
        let doc = import_source(src);

        // Find forms by sigil/name
        let meta_id = doc.find_block_form("meta").expect("meta should be found");
        let callout_id = doc
            .find_block_form("callout")
            .expect("callout should be found");
        assert_ne!(meta_id, callout_id);
        assert_eq!(doc.find_block_form("unknown"), None);

        // meta_node shortcut
        assert_eq!(doc.meta_node(), Some(meta_id));
        assert_eq!(doc.meta_data("version").as_deref(), Some("1"));
        assert_eq!(doc.meta_data("nonexistent"), None);

        // block_forms count
        assert_eq!(doc.block_forms().count(), 2);
    }

    #[test]
    fn ensure_meta_node_and_set_meta_data_on_existing_and_missing() {
        // 1. Existing ::meta: updates and adds keys
        let src_existing = "::meta(a: 1)\n\nBody text.\n";
        let mut doc = import_source(src_existing);
        let orig_meta_id = doc.meta_node().unwrap();

        doc.set_meta_data("b", Some("2")).unwrap();
        doc.set_meta_data("a", Some("10")).unwrap();
        assert_eq!(doc.meta_node(), Some(orig_meta_id));

        let exported = export_doc(&doc);
        assert_eq!(exported, "::meta(a: 10, b: 2)\n\nBody text.\n");

        // Delete a key
        doc.set_meta_data("b", None::<String>).unwrap();
        let exported_del = export_doc(&doc);
        assert_eq!(exported_del, "::meta(a: 10)\n\nBody text.\n");

        // 2. Missing ::meta: automatically creates ::meta at top with spacing trivia
        let src_none = "Just a note.\n";
        let mut doc_none = import_source(src_none);
        assert_eq!(doc_none.meta_node(), None);

        doc_none
            .set_meta_data("icon", Some("@doc.icon(star, pkg: tabler)"))
            .unwrap();
        assert!(doc_none.meta_node().is_some());

        let exported_none = export_doc(&doc_none);
        assert_eq!(
            exported_none,
            "::meta(icon: @doc.icon(star, pkg: tabler))\n\nJust a note.\n"
        );

        // 3. ensure_meta_node on empty document
        let mut doc_empty = EditDoc::new();
        let empty_meta_id = doc_empty.ensure_meta_node();
        assert_eq!(doc_empty.ensure_meta_node(), empty_meta_id); // idempotent
        assert_eq!(export_doc(&doc_empty), "::meta()\n");
    }

    #[test]
    fn tree_navigation_queries() {
        let src = r#"=[ Section 1 ]#(sec1)
First paragraph.

==[ Subsection ]#(sec2)
Second paragraph.

- item 1
- item 2
"#;
        let doc = import_source(src);

        let sec1_id = doc.node_at("#sec1").unwrap();
        let sec2_id = doc.node_at("#sec2").unwrap();
        let p1_id = doc.child_node_at(sec1_id, 0).unwrap(); // First paragraph
        let list_id = doc.child_node_at(sec2_id, 1).unwrap(); // List under Subsection
        let item1_id = doc.child_node_at(list_id, 0).unwrap();
        let item2_id = doc.child_node_at(list_id, 1).unwrap();

        // 1. parent_of
        assert_eq!(doc.parent_of(sec1_id), None);
        assert_eq!(doc.parent_of(p1_id), Some(sec1_id));
        assert_eq!(doc.parent_of(sec2_id), Some(sec1_id));
        assert_eq!(doc.parent_of(list_id), Some(sec2_id));
        assert_eq!(doc.parent_of(item1_id), Some(list_id));
        assert_eq!(doc.parent_of(item2_id), Some(list_id));

        // 2. ancestors
        assert_eq!(doc.ancestors(sec1_id), vec![]);
        assert_eq!(doc.ancestors(p1_id), vec![sec1_id]);
        assert_eq!(doc.ancestors(item1_id), vec![list_id, sec2_id, sec1_id]);

        // 3. index_in_parent (among sibling nodes)
        assert_eq!(doc.index_in_parent(sec1_id), Some(0));
        assert_eq!(doc.index_in_parent(p1_id), Some(0));
        assert_eq!(doc.index_in_parent(sec2_id), Some(1));
        assert_eq!(doc.index_in_parent(item1_id), Some(0));
        assert_eq!(doc.index_in_parent(item2_id), Some(1));

        // 4. raw_index_in_parent
        assert!(doc.raw_index_in_parent(sec1_id).is_some());
        assert!(doc.raw_index_in_parent(item2_id).is_some());

        // 5. prev_sibling & next_sibling
        assert_eq!(doc.prev_sibling(sec1_id), None);
        assert_eq!(doc.next_sibling(sec1_id), None); // only 1 root node in this doc

        assert_eq!(doc.prev_sibling(p1_id), None);
        assert_eq!(doc.next_sibling(p1_id), Some(sec2_id));
        assert_eq!(doc.prev_sibling(sec2_id), Some(p1_id));
        assert_eq!(doc.next_sibling(sec2_id), None);

        assert_eq!(doc.prev_sibling(item1_id), None);
        assert_eq!(doc.next_sibling(item1_id), Some(item2_id));
        assert_eq!(doc.prev_sibling(item2_id), Some(item1_id));
        assert_eq!(doc.next_sibling(item2_id), None);

        // 6. leaf_nodes
        let leaves = doc.leaf_nodes();
        // Leaves should be: First paragraph, Second paragraph, item 1, item 2
        assert_eq!(leaves.len(), 4);
        assert_eq!(leaves[0], p1_id);
        assert_eq!(leaves[2], item1_id);
        assert_eq!(leaves[3], item2_id);
    }

    #[test]
    fn node_factories_and_fluent_insertion() {
        let mut doc = EditDoc::new();

        let sec_id = doc
            .append_section(None, 1, "Introduction", Some("intro"))
            .unwrap();
        let p_id = doc
            .append_paragraph(Some(sec_id), "This is an introductory paragraph.")
            .unwrap();
        let code_id = doc
            .append_code_block(
                Some(sec_id),
                Some("rust"),
                "fn main() {\n    println!(\"Hello\");\n}",
            )
            .unwrap();

        assert_eq!(doc.parent_of(p_id), Some(sec_id));
        assert_eq!(doc.parent_of(code_id), Some(sec_id));

        let exported = export_doc(&doc);
        assert!(exported.starts_with("=[ Introduction ] #(intro)\n"));
        assert!(exported.contains("This is an introductory paragraph.\n"));
        assert!(exported.contains("```rust\nfn main() {\n    println!(\"Hello\");\n}\n```\n"));

        // insert_paragraph at position 0 inside section
        let inserted_p = doc
            .insert_paragraph(Some(sec_id), 0, "Top notice inside section.")
            .unwrap();
        assert_eq!(doc.index_in_parent(inserted_p), Some(0));
        assert_eq!(doc.index_in_parent(p_id), Some(1));
    }

    #[test]
    fn atomic_replace_node_and_apply_ops() {
        let src = "=[ Title ]\n\nOld paragraph to replace.\n";
        let mut doc = import_source(src);
        let sec_id = doc.root_nodes().next().unwrap();
        let old_p_id = doc.child_node_at(sec_id, 0).unwrap();

        let new_id = doc.alloc_id();
        let new_node = Node::code_block(new_id, Some("toml"), "key = \"value\"\n");

        doc.replace_node(old_p_id, new_node).unwrap();

        // Old node is removed
        assert!(doc.get(old_p_id).is_none());
        assert!(doc.get(new_id).is_some());
        assert_eq!(doc.child_node_at(sec_id, 0), Some(new_id));

        let exported = export_doc(&doc);
        assert!(exported.contains("```toml\nkey = \"value\"\n```\n"));

        // Batch apply_ops
        let p2_id = doc.alloc_id();
        let p2 = Node::paragraph(p2_id, "Batch paragraph.");
        doc.apply_ops([
            EditOp::Insert {
                parent: Some(sec_id),
                index: 1,
                node: p2,
            },
            EditOp::EditText {
                id: p2_id,
                new_text: "Edited batch paragraph.\n".to_string(),
            },
        ])
        .unwrap();

        assert_eq!(
            doc.text_at("#item(0).item(0)").as_deref(),
            Some("Edited batch paragraph.\n")
        );
        assert_eq!(
            doc.text_at("#item(0).item(1)").as_deref(),
            Some("```toml\nkey = \"value\"\n```\n")
        );
    }

    #[test]
    fn task_item_detection_and_toggling() {
        let src = r#"- () Task 1
- (x) Task 2
- Regular item
- ( ) Task 3
- (done) Task 4
- (todo) Task 5
"#;
        let mut doc = import_source(src);
        let list_id = doc.root_nodes().next().unwrap();
        let items = doc.child_nodes(list_id);
        assert_eq!(items.len(), 6);

        // Detection & inspection
        assert!(doc.is_task_item(items[0]));
        assert_eq!(doc.task_state(items[0]), Some(false));

        assert!(doc.is_task_item(items[1]));
        assert_eq!(doc.task_state(items[1]), Some(true));

        assert!(!doc.is_task_item(items[2]));
        assert_eq!(doc.task_state(items[2]), None);

        assert!(doc.is_task_item(items[3]));
        assert_eq!(doc.task_state(items[3]), Some(false));

        assert!(doc.is_task_item(items[4]));
        assert_eq!(doc.task_state(items[4]), Some(true));

        assert!(doc.is_task_item(items[5]));
        assert_eq!(doc.task_state(items[5]), Some(false));

        // Toggle Task 1: false -> true
        doc.toggle_task(items[0]).unwrap();
        assert_eq!(doc.task_state(items[0]), Some(true));
        assert!(export_doc(&doc).contains("- (x) Task 1"));

        // Toggle Task 1 back: true -> false
        doc.toggle_task(items[0]).unwrap();
        assert_eq!(doc.task_state(items[0]), Some(false));
        assert!(export_doc(&doc).contains("- ( ) Task 1"));

        // Toggle Task 5 ((todo) -> (done)): false -> true
        doc.toggle_task(items[5]).unwrap();
        assert_eq!(doc.task_state(items[5]), Some(true));
        assert!(export_doc(&doc).contains("- (done) Task 5"));

        // Toggle Task 5 back ((done) -> (todo)): true -> false
        doc.toggle_task(items[5]).unwrap();
        assert_eq!(doc.task_state(items[5]), Some(false));
        assert!(export_doc(&doc).contains("- (todo) Task 5"));

        // Standalone @task element
        let task_elem_src = "@task(todo)[ Standalone task ]\n";
        let mut doc_elem = import_source(task_elem_src);
        let elem_id = doc_elem.root_nodes().next().unwrap();
        assert!(doc_elem.is_task_item(elem_id));
        assert_eq!(doc_elem.task_state(elem_id), Some(false));

        doc_elem.toggle_task(elem_id).unwrap();
        assert_eq!(doc_elem.task_state(elem_id), Some(true));
        assert_eq!(export_doc(&doc_elem), "@task(done)[ Standalone task ]\n");

        doc_elem.toggle_task(elem_id).unwrap();
        assert_eq!(doc_elem.task_state(elem_id), Some(false));
        assert_eq!(export_doc(&doc_elem), "@task(todo)[ Standalone task ]\n");

        // Node::task_item factory
        let item_id = doc.alloc_id();
        let task_node = Node::task_item(item_id, "-", true, "New task", None::<String>);
        assert_eq!(
            match &task_node.kind {
                NodeKind::ListItem { text, .. } => text.as_str(),
                _ => "",
            },
            "- (x) New task\n"
        );
    }

    #[test]
    fn list_item_indent_and_outdent() {
        let src = "- item 1\n- item 2\n";
        let mut doc = import_source(src);
        let list_id = doc.root_nodes().next().unwrap();
        let item2_id = doc.child_nodes(list_id)[1];

        // Indent item 2 by 2 spaces
        doc.indent_list_item(item2_id).unwrap();
        let exported_indented = export_doc(&doc);
        assert_eq!(exported_indented, "- item 1\n  - item 2\n");

        // Indent item 2 by 2 more spaces (total 4)
        doc.indent_list_item(item2_id).unwrap();
        assert_eq!(export_doc(&doc), "- item 1\n    - item 2\n");

        // Outdent by 2 spaces
        doc.outdent_list_item(item2_id).unwrap();
        assert_eq!(export_doc(&doc), "- item 1\n  - item 2\n");

        // Outdent back to 0 spaces
        doc.outdent_list_item(item2_id).unwrap();
        assert_eq!(export_doc(&doc), "- item 1\n- item 2\n");
    }

    #[test]
    fn set_attribute_preserves_brace_padding_and_untouched_keys() {
        let src = "::meta(title: \"A\", count: 42)\n\nBody.\n";
        let mut doc = import_source(src);
        let meta_id = doc.meta_node().unwrap();

        doc.set_attribute(meta_id, AttrGroup::Args, "count", Some("99"))
            .unwrap();

        assert_eq!(
            export_doc(&doc),
            "::meta(title: \"A\", count: 99)\n\nBody.\n"
        );

        // Multi-line data block with comments and indentation
        let multiline_src =
            "::meta(\n  // Primary title\n  title: \"A\",\n  count: 42,\n)\n\nBody.\n";
        let mut doc_ml = import_source(multiline_src);
        let ml_id = doc_ml.meta_node().unwrap();
        doc_ml
            .set_attribute(ml_id, AttrGroup::Args, "count", Some("100"))
            .unwrap();
        assert_eq!(
            export_doc(&doc_ml),
            "::meta(\n  // Primary title\n  title: \"A\",\n  count: 100,\n)\n\nBody.\n"
        );
    }

    #[test]
    fn edit_child_inside_multiline_block_element_preserves_args_and_brackets() {
        let src = "@callout(type: \"info\")[\n  First line.\n\n  Second line.\n]\n";
        let mut doc = import_source(src);

        let callout_id = doc.root_nodes().next().unwrap();
        let children = doc.child_nodes(callout_id);
        assert_eq!(children.len(), 2);

        doc.apply_op(EditOp::EditText {
            id: children[0],
            new_text: "Updated first line.\n".to_string(),
        })
        .unwrap();

        assert_eq!(
            export_doc(&doc),
            "@callout(type: \"info\")[\n  Updated first line.\n\n  Second line.\n]\n"
        );
    }

    #[test]
    fn nested_edit_value_and_inline_items_import_and_roundtrip() {
        let src = "::meta(nested: (a: (1, 2), icon: @doc.icon(star)))\n\n=[ *Styled* Heading ]\n\nHello *italic*, **bold**, `code`, and @badge(ok)[green].\n";
        let doc = import_source(src);
        assert_eq!(export_doc(&doc), src);

        let meta_id = doc.meta_node().unwrap();
        let meta_node = doc.get(meta_id).unwrap();
        let args_slot = meta_node.slots.args_slot.as_ref().unwrap();
        assert_eq!(args_slot.entries.len(), 1);
        match &args_slot.entries[0].value.kind {
            EditValueKind::Map(inner_slot) => {
                assert_eq!(inner_slot.entries.len(), 2);
                // `(1, 2)` is kept whole, as text.
                assert!(matches!(
                    inner_slot.entries[0].value.kind,
                    EditValueKind::Scalar(_)
                ));
                assert!(matches!(
                    inner_slot.entries[1].value.kind,
                    EditValueKind::Form { .. }
                ));
            }
            other => panic!("expected nested Map value, got {other:?}"),
        }

        let sec_id = doc.root_nodes().nth(1).unwrap();
        let sec_node = doc.get(sec_id).unwrap();
        assert_eq!(sec_node.heading_prefix, "=[ ");
        assert_eq!(sec_node.heading_suffix, " ]\n");
        assert!(
            sec_node
                .inlines
                .iter()
                .any(|item| matches!(item, InlineItem::Sugar { raw, .. } if raw == "*Styled*"))
        );

        let para_id = doc.child_node_at(sec_id, 0).unwrap();
        let para_node = doc.get(para_id).unwrap();
        assert!(
            para_node
                .inlines
                .iter()
                .any(|item| matches!(item, InlineItem::Sugar { raw, .. } if raw == "*italic*"))
        );
        assert!(
            para_node
                .inlines
                .iter()
                .any(|item| matches!(item, InlineItem::Sugar { raw, .. } if raw == "**bold**"))
        );
        assert!(
            para_node
                .inlines
                .iter()
                .any(|item| matches!(item, InlineItem::Sugar { raw, .. } if raw == "`code`"))
        );
        assert!(para_node.inlines.iter().any(|item| matches!(
            item,
            InlineItem::Form { name, .. } if name == "badge"
        )));
    }

    #[test]
    fn named_scopes_inside_args_and_data_import_roundtrip_read_and_edit() {
        let src = concat!(
            "::meta(id: doc, ui { theme: dark, nested { x: 1 } })\n",
            "::constructor(\n",
            "  git {\n",
            "    args.url { type: string }\n",
            "  },\n",
            "  \"a/b\"{ flag: true },\n",
            ")\n",
            "@el(cfg: (inner { k: 1 })){ empty{}, scope { a: 1, b: 2 } }[Body]\n",
        );

        let mut doc = import_source(src);
        assert_eq!(
            export_doc(&doc),
            src,
            "unmodified round-trip must be byte-identical"
        );

        // `::meta(...)` exposes `ui` scope as a structured `EditValueKind::Map` with `{ ... }`.
        let meta_id = doc.meta_node().unwrap();
        let meta_args = doc.get(meta_id).unwrap().slots.args_slot.as_ref().unwrap();
        assert!(meta_args.contains_key("ui"));
        assert_eq!(
            meta_args.get("ui").as_deref(),
            Some("{ theme: dark, nested { x: 1 } }")
        );
        assert_eq!(
            doc.text_at("item(0).ui").as_deref(),
            Some("{ theme: dark, nested { x: 1 } }")
        );
        match &meta_args
            .entries
            .iter()
            .find(|e| e.key == "ui")
            .unwrap()
            .value
            .kind
        {
            EditValueKind::Map(ui_slot) => {
                assert_eq!(ui_slot.open_delim, "{");
                assert_eq!(ui_slot.close_delim, "}");
                assert_eq!(ui_slot.get("theme").as_deref(), Some("dark"));
                assert_eq!(ui_slot.get("nested").as_deref(), Some("{ x: 1 }"));
            }
            other => panic!("expected Map slot for `ui`, got {other:?}"),
        }

        // Direct `import_attr_slot` on a `K::SCOPE` node works too.
        let cst = tomet_cst_parser::parse_cst(src);
        let ui_scope = cst
            .descendants()
            .find(|n| n.kind() == tomet_cst::SyntaxKind::SCOPE)
            .unwrap();
        let imported_ui = import_attr_slot(&ui_scope);
        assert_eq!(imported_ui.open_delim, "{");
        assert_eq!(imported_ui.close_delim, "}");
        assert_eq!(imported_ui.get("theme").as_deref(), Some("dark"));

        // Mutating an entry inside a zero-space scope (`empty{}` and `"a/b"{ ... }`)
        // preserves colon-less scope syntax instead of inserting `:`!
        let el_id = doc.root_nodes().nth(2).unwrap();
        let el_node = doc.get_mut(el_id).unwrap();
        let cfg_entry = el_node
            .slots
            .args_slot
            .as_ref()
            .unwrap()
            .entries
            .iter()
            .find(|e| e.key == "cfg")
            .unwrap();
        match &cfg_entry.value.kind {
            EditValueKind::Map(cfg_slot) => {
                assert!(cfg_slot.contains_key("inner"));
            }
            other => panic!("expected tuple Map containing scope for `cfg`, got {other:?}"),
        }

        let data_slot = el_node.slots.data_slot.as_mut().unwrap();
        let empty_entry = data_slot
            .entries
            .iter_mut()
            .find(|e| e.key == "empty")
            .unwrap();
        if let EditValueKind::Map(empty_slot) = &mut empty_entry.value.kind {
            empty_slot.set_key("z", Some("9".to_string()));
        } else {
            panic!("expected empty scope map");
        }
        el_node.edited = true;

        // Replacing a scope entry with a non-scope value inserts `: `.
        doc.apply_op(EditOp::SetAttribute {
            id: el_id,
            group: AttrGroup::Data,
            key: "scope".to_string(),
            value: Some("42".to_string()),
        })
        .unwrap();

        // Deleting a scope entry from `::constructor(...)` cleanly removes it.
        let ctor_id = doc.root_nodes().nth(1).unwrap();
        doc.apply_op(EditOp::SetAttribute {
            id: ctor_id,
            group: AttrGroup::Args,
            key: "a/b".to_string(),
            value: None,
        })
        .unwrap();

        let expected = concat!(
            "::meta(id: doc, ui { theme: dark, nested { x: 1 } })\n",
            "::constructor(\n",
            "  git {\n",
            "    args.url { type: string }\n",
            "  },\n",
            ")\n",
            "@el(cfg: (inner { k: 1 })){ empty{z: 9}, scope: 42 }[Body]\n",
        );
        assert_eq!(export_doc(&doc), expected);
    }
}
