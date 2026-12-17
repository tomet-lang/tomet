//! =[ tree-sitter-cotomet ]
//!
//! Rust binding for the cotomet tree-sitter grammar (`grammar.js` at the crate
//! root; `src/parser.c` etc. are generated from it by
//! `npx tree-sitter-cli@0.26.12 generate`, then compiled by the crate's build script).
//!
//! This grammar exists for editor syntax highlighting of a standalone cotomet
//! file (`.ctmt`), not as a source of truth -- that is `cotomet`'s job. It
//! is an approximation, and a test in the `tomet-tests` package
//! runs a corpus through both to catch the two drifting apart. What it
//! simplifies:
//!
//! -| **A `:` ends a key only at the start of an entry.** The parser reads
//!  | `note: see: this` as the text `see: this`, and so does the grammar; but
//!  | in a file or a tuple an entry that starts `x: y` is a pair, and a bare
//!  | scalar there holds a `:` only when text runs straight on after it
//!  | (`12:30`). Entries need no separator in the grammar, where the parser
//!  | wants a newline or a `,` (it reads the rest of the line as one scalar).
//! -| **A bare scalar is not typed here.** `none`, `auto`, `true`, `false` and a
//!  | number are the highlight query's business, decided from the node's
//!  | text, so the tree has one `scalar` node for all of them.
//! -| **A top-level bare value is accepted.** A `.ctmt` document is `name { ... }`
//!  | scopes and `key: value` entries (`cotomet::parse_document`); the grammar reads a stray
//!  | value at top level as the value it is, while refusing bare values inside a `scope`.
//! -| **An attribute may stand anywhere an entry may.** The parser reads
//!  | `::name(args)` only before the first entry; the grammar has no
//!  | notion of "before", so one after an entry is read as an attribute too.
//! -| **No block comments.** cotomet has `//` only; `/* */` is a tomet
//!  | document construct.
//! -| **Content is text.** `key: [ ... ]` and a `|` run hold Tomet, which the
//!  | grammar does not read: brackets nest (an escaped `\[` is not told apart),
//!  | and a run is its lines, continued by any line that opens with a `|`
//!  | whatever its column.
//!
//! An attribute is `::name(args)`. The `(args)` are required, even empty
//! (`::meta()`), and are all of it: `::meta{ a: 1 }`, `::meta(a: 1){ b: 2 }` and a
//! bare `::meta` are errors in the parser and in the grammar alike.
//!
//! A scope is `name { ... }` (colon-less, where `name` is bare/dotted or
//! quoted), allowed wherever named entries may appear (at top level, inside
//! another scope, and inside `(...)` tuples, constructors, or attribute groups),
//! holding `key: value` pairs and inner scopes (empty `{}` is allowed).
//! Anonymous `{ ... }` is not a value container, so `name: { ... }`,
//! `({ ... })`, `ctor({ ... })`, and `::meta({ ... })` are syntax errors.
//!
//! A type slot is `<$name>` or `<$name(args)>`, accepted in both pair-key and
//! value positions (for `.blueprint.ctmt` schema files).

use tree_sitter_language::LanguageFn;

unsafe extern "C" {
    fn tree_sitter_cotomet() -> *const ();
}

/// The tree-sitter language function for cotomet. Convert to a
/// `tree_sitter::Language` via `.into()` to build a `tree_sitter::Parser`.
pub const LANGUAGE: LanguageFn = unsafe { LanguageFn::from_raw(tree_sitter_cotomet) };

/// The grammar's `node-types.json`.
pub const NODE_TYPES: &str = include_str!("node-types.json");

/// The grammar's `highlights.scm` query string for syntax highlighting.
pub const HIGHLIGHTS_QUERY: &str = include_str!("../queries/highlights.scm");

#[cfg(test)]
mod tests {
    use super::*;
    use tree_sitter::{Parser, Query, QueryCursor, StreamingIterator};

    fn parse(src: &str) -> tree_sitter::Tree {
        let mut parser = Parser::new();
        parser
            .set_language(&LANGUAGE.into())
            .expect("failed to load the cotomet grammar");
        parser.parse(src, None).expect("parse returned None")
    }

    /// The tree as an S-expression, without the positions.
    fn sexp(src: &str) -> String {
        parse(src).root_node().to_sexp()
    }

    /// Every `(capture name, text)` the highlight query makes over `src`.
    fn highlights(src: &str) -> Vec<(String, String)> {
        let tree = parse(src);
        let query = Query::new(&LANGUAGE.into(), HIGHLIGHTS_QUERY).expect("query compiles");
        let mut cursor = QueryCursor::new();
        let mut matches = cursor.matches(&query, tree.root_node(), src.as_bytes());
        let mut captured = Vec::new();
        while let Some(m) = matches.next() {
            for c in m.captures {
                let name = query.capture_names()[c.index as usize].to_string();
                captured.push((name, src[c.node.byte_range()].to_string()));
            }
        }
        captured
    }

    #[test]
    fn a_file_of_entries_has_no_error() {
        for src in [
            "",
            "// only a comment\n",
            "a: 1\nb: two words\nc: true, d: none\n",
            "\"tmtroot/a.tmt\": \"../a.tmt\"\n",
            "m: ( x: 1, y: ( z: 2 ) )\n",
            "m: (\n  x: 1\n  y: 2\n)\n",
            "l: (1, 2, 3)\n",
            "l: (\n  a,\n  b\n)\n",
            "n: ()\none: (x)\nnested: ((a), (b, c), ())\nname: string(abc)\n",
            "t: list(string)\n",
            "m: ( l: (1), n: (( k: v ), \"s\") )\n",
            "url: https://example.com/a//b\n",
            "path: ../vocab/x.tmt\nabs: /usr/bin\n",
            "k:\n  v\n",
            "a: 1 // note\n// header\nb: 2\n",
            "s: \"multi\nline \\\" escaped\"\n",
            "e: enum(x)\n",
            "a: 1\r\nb: 2\r\n",
            "host: localhost:8080\nt: 12:30\nratio: 1:2:3 and more\n",
        ] {
            let tree = parse(src);
            assert!(
                !tree.root_node().has_error(),
                "{src:?} -> {}",
                tree.root_node().to_sexp()
            );
        }
        for bad in ["m: { x: 1, y: 2 }\n", "m: { l: (1) }\n"] {
            let tree = parse(bad);
            assert!(
                tree.root_node().has_error(),
                "expected error for value-position braced map in cotomet: {bad:?}"
            );
        }
    }

    #[test]
    fn a_key_a_value_and_a_constructor_are_told_apart_by_what_follows() {
        assert_eq!(
            sexp("a: 1\n"),
            "(document (pair key: (key) value: (scalar (word))))"
        );
        assert_eq!(
            sexp("\"k\": v\n"),
            "(document (pair key: (quoted_key) value: (scalar (word))))"
        );
        assert_eq!(
            sexp("a: hello world\n"),
            "(document (pair key: (key) value: (scalar (word) (word))))"
        );
        assert_eq!(
            sexp("l: list(a)\n"),
            "(document (pair key: (key) value: (constructor name: (name) (scalar (word)))))"
        );
        assert_eq!(
            sexp("l: (a)\n"),
            "(document (pair key: (key) value: (tuple (scalar (word)))))"
        );
        assert_eq!(
            sexp("l: ()\n"),
            "(document (pair key: (key) value: (tuple)))"
        );
        assert_eq!(
            sexp("l: (a: 1, b)\n"),
            "(document (pair key: (key) value: (tuple (pair key: (key) value: (scalar (word))) (scalar (word)))))"
        );
        // a word with nothing after it is a value, not a key
        assert_eq!(sexp("x\n"), "(document (scalar (word)))");
    }

    #[test]
    fn a_scheme_colon_does_not_make_a_key() {
        assert_eq!(
            sexp("u: https://example.com\n"),
            "(document (pair key: (key) value: (scalar (word))))"
        );
    }

    #[test]
    fn a_colon_that_runs_on_belongs_to_the_scalar() {
        assert_eq!(
            sexp("host: localhost:8080\n"),
            "(document (pair key: (key) value: (scalar (word))))"
        );
        // and a `: ` still ends the key
        assert_eq!(
            sexp("a: b\n"),
            "(document (pair key: (key) value: (scalar (word))))"
        );
    }

    #[test]
    fn a_colon_and_space_inside_a_value_is_text() {
        assert_eq!(
            sexp("note: see: this one\n"),
            "(document (pair key: (key) value: (scalar (word) (word) (word))))"
        );
        assert_eq!(
            sexp("sep: 1 b: 2\n"),
            "(document (pair key: (key) value: (scalar (word) (word) (word))))"
        );
    }

    #[test]
    fn a_comment_ends_a_scalar() {
        assert_eq!(
            sexp("a: hello world // note\n"),
            "(document (pair key: (key) value: (scalar (word) (word))) (comment))"
        );
    }

    #[test]
    fn highlights_type_a_scalar_from_its_text() {
        let captured = highlights("a: none\nb: true\nc: -12.5e3\nd: 007\ne: two words\nf: \"s\"\n");
        for (name, text) in [
            ("constant.builtin", "none"),
            ("constant.builtin", "true"),
            ("number", "-12.5e3"),
            // not a JSON number, so a string
            ("string", "007"),
            ("string", "two words"),
            ("string", "\"s\""),
            ("property", "a"),
            ("punctuation.delimiter", ":"),
        ] {
            assert!(
                captured.contains(&(name.into(), text.into())),
                "{name} {text:?} in {captured:?}"
            );
        }
        // a scalar is exactly one of the three
        for text in ["none", "true", "-12.5e3", "007", "two words"] {
            let n = captured
                .iter()
                .filter(|(name, t)| {
                    t == text && matches!(name.as_str(), "constant.builtin" | "number" | "string")
                })
                .count();
            assert_eq!(n, 1, "{text:?} in {captured:?}");
        }
    }

    #[test]
    fn an_attribute_needs_its_parenthesised_arguments() {
        for src in [
            "::kind(catalog, 2)\n",
            "::meta()\n",
            "::meta(title: \"Catalog\", tags: (a, b))\n",
            "::meta(\n  title: \"x\"\n)\na: 1\n",
            "::config(format: json, strict: true)\n",
            "::macro(gh: \"https://x/${1}\")\n::var(a: 1)\n",
        ] {
            let tree = parse(src);
            assert!(
                !tree.root_node().has_error(),
                "{src:?} -> {}",
                tree.root_node().to_sexp()
            );
        }
        for src in [
            "::meta\n",
            "::meta{ a: 1 }\n",
            "::meta{}\n",
            "::config(format: json){ strict: true }\n",
        ] {
            let tree = parse(src);
            assert!(
                tree.root_node().has_error(),
                "{src:?} -> {}",
                tree.root_node().to_sexp()
            );
        }
        assert_eq!(
            sexp("::config(format: json, strict: true)\n"),
            "(document (attribute name: (name) arguments: (arguments (pair key: (key) value: (scalar (word))) (pair key: (key) value: (scalar (word))))))"
        );
    }

    #[test]
    fn highlights_name_the_resolved_constructors_as_builtin() {
        let captured = highlights("l: string(1)\nx: custom(1)\nt: list(string)\n");
        assert!(captured.contains(&("function.builtin".into(), "string".into())));
        assert!(captured.contains(&("function".into(), "custom".into())));
        // `list` is a type, not a resolved constructor.
        assert!(captured.contains(&("function".into(), "list".into())));
        assert!(!captured.contains(&("function.builtin".into(), "list".into())));
    }

    #[test]
    fn highlights_a_quoted_key_as_a_property_and_a_comment_as_a_comment() {
        let captured = highlights("// header\n\"a/b\": 1\n");
        assert!(captured.contains(&("comment".into(), "// header".into())));
        assert!(captured.contains(&("property".into(), "\"a/b\"".into())));
        // and a key is not also a string
        assert!(!captured.contains(&("string".into(), "\"a/b\"".into())));
    }

    #[test]
    fn the_other_queries_compile() {
        for src in [
            include_str!("../queries/brackets.scm"),
            include_str!("../queries/folds.scm"),
            include_str!("../queries/indents.scm"),
        ] {
            Query::new(&LANGUAGE.into(), src).expect("query compiles");
        }
    }

    #[test]
    fn a_scope_accepts_pairs_nested_scopes_and_empty_blocks() {
        assert_eq!(
            sexp("book {\n  title: \"x\"\n}\n"),
            "(document (scope name: (name) (pair key: (key) value: (string))))"
        );
        assert_eq!(
            sexp("ui.markers {\n  enable: true\n}\n"),
            "(document (scope name: (name) (pair key: (key) value: (scalar (word)))))"
        );
        assert_eq!(
            sexp("\"a/b\" { c: 1 }\n"),
            "(document (scope name: (quoted_name) (pair key: (key) value: (scalar (word)))))"
        );
        assert_eq!(sexp("empty {}\n"), "(document (scope name: (name)))");
        assert_eq!(
            sexp("notes {\n  // only a comment\n}\n"),
            "(document (scope name: (name) (comment)))"
        );
        assert_eq!(
            sexp("ui {\n  markers {\n    enable: true\n  }\n}\n"),
            "(document (scope name: (name) (scope name: (name) (pair key: (key) value: (scalar (word))))))"
        );

        let shelf = r##"book {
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
  )
}

ui.hero_chips: (
  (status, label: "Status")
  (updated, format: "YYYY-MM-DD")
  (author, label: "Author")
)
"##;
        let tree = parse(shelf);
        assert!(
            !tree.root_node().has_error(),
            "shelf.ctmt-style scopes -> {}",
            tree.root_node().to_sexp()
        );
    }

    #[test]
    fn named_scopes_parse_in_parens_while_anonymous_braces_are_rejected() {
        for good in [
            "a: (b { c: 1 })\n",
            "a: (\"x/y\" { c: 1 })\n",
            "a: call(b { c: 1 })\n",
            "::constructor(git { args.url { type: string } })\n",
            "::meta(a: 1, ui { theme: dark })\n",
        ] {
            let tree = parse(good);
            assert!(
                !tree.root_node().has_error(),
                "expected valid parse for {good:?} -> {}",
                tree.root_node().to_sexp()
            );
            assert!(
                tree.root_node().to_sexp().contains("(scope"),
                "expected scope node in {good:?} -> {}",
                tree.root_node().to_sexp()
            );
        }

        for bad in [
            "book: { title: \"x\" }\n",
            "a: ({ c: 1 })\n",
            "a: (k: { c: 1 })\n",
            "a: call({ c: 1 })\n",
            "::meta({ c: 1 })\n",
            "book { stray }\n",
            "book {\n  title: \"x\"\n",
        ] {
            let tree = parse(bad);
            assert!(
                tree.root_node().has_error(),
                "expected syntax error for {bad:?} -> {}",
                tree.root_node().to_sexp()
            );
        }
    }

    #[test]
    fn highlights_name_scopes_distinctly_without_capturing_quoted_name_as_string() {
        let captured = highlights("book {\n  title: \"x\"\n}\n\"a/b\" {\n  c: 1\n}\n");
        assert!(captured.contains(&("type".into(), "book".into())));
        assert!(captured.contains(&("type".into(), "\"a/b\"".into())));
        assert!(captured.contains(&("property".into(), "title".into())));
        assert!(captured.contains(&("property".into(), "c".into())));
        assert!(captured.contains(&("string".into(), "\"x\"".into())));
        assert!(!captured.contains(&("string".into(), "\"a/b\"".into())));
        assert!(!captured.contains(&("property".into(), "book".into())));
        assert!(!captured.contains(&("property".into(), "\"a/b\"".into())));
    }

    #[test]
    fn type_slots_parse_and_highlight_in_keys_values_and_blueprint_scopes() {
        for good in [
            "name: <$string>\n",
            "mode: <$enum(a, b, optional: true)>\n",
            "<$string(optional: true)>: <$int>\n",
            "items: (<$string>, <$bool(default: false)>)\n",
            "::upstream(<$string(optional: true)>: <$catasto.git>)\n",
            "book {\n  title: <$string>\n  <$string>: <$enum(\"a\", \"b\", optional: true)>\n}\n",
        ] {
            let tree = parse(good);
            assert!(
                !tree.root_node().has_error(),
                "expected valid type_slot parse for {good:?} -> {}",
                tree.root_node().to_sexp()
            );
            assert!(
                tree.root_node().to_sexp().contains("(type_slot"),
                "expected type_slot node in {good:?} -> {}",
                tree.root_node().to_sexp()
            );
        }

        for bad in ["a: <$unclosed\n", "a: <$string\n  b: 1\n"] {
            let tree = parse(bad);
            assert!(
                tree.root_node().has_error(),
                "expected syntax error for unclosed type slot {bad:?} -> {}",
                tree.root_node().to_sexp()
            );
        }

        let captured = highlights("<$string(optional: true)>: <$int>\n");
        assert!(captured.contains(&("type".into(), "<$string".into())));
        assert!(captured.contains(&("type".into(), "<$int".into())));
        assert!(captured.contains(&("type".into(), ">".into())));
        assert!(captured.contains(&("property".into(), "optional".into())));
        assert!(captured.contains(&("constant.builtin".into(), "true".into())));
    }

    #[test]
    fn blueprint_ctmt_with_scopes_and_type_slots_parses_cleanly() {
        let catasto_blueprint =
            include_str!("../../../tmtroot/schema/catasto@0.1.0.blueprint.ctmt");
        let catasto_tree = parse(catasto_blueprint);
        assert!(
            !catasto_tree.root_node().has_error(),
            "catasto@0.1.0.blueprint.ctmt -> {}",
            catasto_tree.root_node().to_sexp()
        );

        let scoped_blueprint = r#"
::kind(blueprint)
::blueprint(shelf)
::meta(<$string(optional: true)>: <$string>)

book {
  title: <$string>
  lang:  <$string(default: "en")>
  dest:  <$string(optional: true)>
}

ui.markers {
  enable: <$bool(default: true)>
  custom: (<$string>: <$enum(string, icon, optional: true)>)
}

<$string>: <$enum(string, (title: string, weight: int(optional: true)))>
"#;
        let tree = parse(scoped_blueprint);
        let sexp = tree.root_node().to_sexp();
        assert!(!tree.root_node().has_error(), "scoped blueprint -> {sexp}");
        assert!(sexp.contains("(scope"));
        assert!(sexp.contains("(type_slot"));
    }

    #[test]
    fn type_slot_scope_heads_and_dotted_paths_parse_cleanly() {
        for src in [
            "<$string> { a: <$int> }\n",
            "<$string>.enable: <$bool>\n",
            "a.<$string> { x: 1 }\n",
            "<$string>.sub { y: 2 }\n",
            "<$ns.type> { a: 1 }\n",
            "a.<$string>.enable: <$bool>\n",
            "\"path/\".\"path/\".\"file.ext\": value\n",
            "\"path1\".\"path2/\".\"file.ext\": value\n",
            "\"a\".\"b\" { \"c\": 1 }\n",
            "a.\"b.c\".d: 1\n",
            "\"a/\".<$string>.x: <$bool>\n",
        ] {
            let tree = parse(src);
            assert!(
                !tree.root_node().has_error(),
                "error in {src:?}: {}",
                tree.root_node().to_sexp()
            );
        }
    }
}
