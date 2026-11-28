//! Bidirectional conversion between CommonMark and `tomet_ast`.
//!
//! =[ Overview ]
//!
//! Handles conversion between CommonMark Markdown and the Tomet Abstract Syntax Tree
//! ([`tomet_ast::File`]), supporting frontmatter, wikilinks, tables, callouts,
//! and standard markup.
//!
//! =[ Key Functions ]
//!
//! - (from_markdown) Parses CommonMark text into a Tomet [`tomet_ast::File`].
//! - (from_markdown_with_options) Parses CommonMark text using custom [`ImportOptions`].
//! - (to_markdown) Converts a Tomet [`tomet_ast::File`] into clean CommonMark text.
//!
//! =[ Key Types ]
//!
//! - (ImportOptions) Options controlling frontmatter and extension parsing.
//!
//! Known-lossy cases are documented where they are implemented: `import`'s module
//! doc for Markdown -> Tomet, `export`'s for the other direction.

mod export;
mod import;

pub use export::to_markdown;
pub use import::{ImportOptions, from_markdown, from_markdown_with_options};

#[cfg(test)]
mod roundtrip_tests {
    use super::*;
    use tomet_html::render_body;

    /// What a document read with no vault has in scope: the vocabularies tomet carries.
    fn carried(doc: &tomet_ast::File) -> tomet_semantics::Bindings {
        tomet_semantics::LoadedVocabularies::default().bindings_for(doc)
    }

    /// Round-trip through both directions and assert the *rendered HTML*
    /// is equivalent, which is the fidelity bar this crate targets -- the
    /// intermediate `.tmt` shape doesn't have to be identical, just render
    /// the same.
    fn assert_html_round_trips(markdown: &str) {
        let doc = from_markdown(markdown);
        let re_markdown = to_markdown(&doc, &carried(&doc));
        let doc2 = from_markdown(&re_markdown);
        assert_eq!(
            render_body(&doc, &carried(&doc)),
            render_body(&doc2, &carried(&doc2)),
            "markdown was:\n{markdown}\nre-emitted as:\n{re_markdown}"
        );
    }

    #[test]
    fn prose_with_inline_formatting_round_trips() {
        assert_html_round_trips(
            "# Title\n\nSome *emphasis* and **strong** and a [link](https://example.com/x).\n",
        );
    }

    #[test]
    fn lists_round_trip() {
        assert_html_round_trips("- one\n- two\n- three\n");
        assert_html_round_trips("1. one\n2. two\n");
    }

    #[test]
    fn code_block_round_trips() {
        assert_html_round_trips("```rust\nfn main() {\n    println!(\"hi\");\n}\n```\n");
    }

    #[test]
    fn image_round_trips() {
        assert_html_round_trips("![a cat](assets/pic.png)\n");
    }

    #[test]
    fn thematic_break_round_trips() {
        assert_html_round_trips("above\n\n---\n\nbelow\n");
    }

    #[test]
    fn single_paragraph_blockquote_round_trips() {
        assert_html_round_trips("> quoted text\n");
    }

    #[test]
    fn table_round_trips() {
        assert_html_round_trips("| col1 | col2 |\n| --- | --- |\n| val1 | val2 |\n");
    }

    #[test]
    fn sigils_and_code_span_round_trip_through_tmt_printer() {
        let md = "\
# 0.6.0

- fix(lsp): handle {$ expr } and $(ref) in hover
- feat: support @file(x) and $name(args) [brackets] #(id) | pipe
- docs: `{$ code }` stays
";
        let imported = from_markdown(md);
        let tmt = tomet_printer::document_to_tm(&imported);
        let reparsed = tomet_ast_parser::parse_file(&tmt)
            .unwrap_or_else(|e| panic!("failed to reparse printed .tmt:\n{tmt}\nerror: {e:?}"));
        let exported = to_markdown(&reparsed, &carried(&reparsed));

        // Plain sigils must not turn into `@raw` code spans on re-export,
        // and the real code span must stay a code span.
        assert!(
            exported.contains("handle {$ expr } and $(ref) in hover"),
            "tmt:\n{tmt}\nexported:\n{exported}"
        );
        assert!(
            exported.contains("support @file(x) and $name(args) \\[brackets\\] #(id) | pipe"),
            "tmt:\n{tmt}\nexported:\n{exported}"
        );
        assert!(
            exported.contains("docs: `{$ code }` stays"),
            "tmt:\n{tmt}\nexported:\n{exported}"
        );
        // Rendered HTML must also be identical across the .tmt round-trip.
        assert_eq!(
            render_body(&imported, &carried(&imported)),
            render_body(&reparsed, &carried(&reparsed)),
            "tmt:\n{tmt}"
        );
    }
}
