//! The printer's source snapshot: every parseable fixture printed back as
//! `.tmt`, compared against a committed reference.
//!
//! The snapshots of the other formats (HTML, CommonMark, Typst, Pandoc) moved
//! with the converters to `tomet-convert`.
//!
//! References are generated from current behavior, so they lock in
//! today's output including any bugs. They are a regression net, not a
//! statement that the output is correct -- when one changes, read the
//! diff and decide, then accept it with:
//!
//! ```text
//! TOMET_UPDATE_REF=1 cargo test -p tomet-tests
//! ```

use tomet_tests::{assert_snapshot, parseable_corpus, snapshot_name};

#[test]
fn printed_source_matches_reference() {
    // The printer rebuilds `.tmt` source from the AST. The roundtrip
    // test checks that the result reparses to the same document; this pins
    // what it actually looks like, which reparsing alone does not.
    for (rel, src) in parseable_corpus() {
        let doc = tomet_ast_parser::parse_document(&src)
            .unwrap_or_else(|e| panic!("{} failed to parse: {e}", rel.display()));
        assert_snapshot(
            &snapshot_name(&rel, "printed.tmt"),
            &tomet_printer::document_to_tmt(&doc),
        );
    }
}
