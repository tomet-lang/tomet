//! Formatting optional line-ending and trailing commas in multi-line `(...)`, `{...}`, and
//! `name { ... }` groups according to `tuple.multiline_comma`.

use tomet_ast_parser::{parse_data_document, parse_document};
use tomet_config::PrinterConfig;
use tomet_cst::{SyntaxElement, SyntaxKind as K, SyntaxNode, SyntaxToken};
use tomet_cst_parser::{parse_cst, parse_cst_data_file};
use tomet_style::MultilineComma;

use crate::clean::collect_raw_spans;
use crate::edit::{Edit, apply_keeping, is_formattable_tuple_group};

/// Formats optional line-ending and trailing commas in multi-line `(...)` (`K::ARGS`),
/// `{...}` (`K::META`), and `name { ... }` (`K::SCOPE`) groups in a `.tmt` document
/// according to `tuple.multiline_comma` (`never`, `between`, or `always`). Unset, `src` is returned
/// unchanged.
///
/// Only groups that span multiple lines (at least one direct newline inside the delimiters) and
/// hold at least one entry are formatted. Single-line groups, same-line separators between entries
/// on the same line (`a: 1, b: 2`), `|` pipe content values, raw/fenced code blocks, interpolation
/// expressions, `$name(...)`, `<$type(...)>`, and error recovery nodes are preserved untouched.
///
/// AST equivalence is verified after editing: if re-parsing fails or changes the `File`, `src` is
/// returned unchanged.
pub fn format_multiline_commas(src: &str, config: &PrinterConfig) -> String {
    format_multiline_commas_with(src, config, parse_cst, parse_document, |doc, spans| {
        collect_raw_spans(doc, spans)
    })
}

/// [`format_multiline_commas`] for a standalone cotomet data file (`.ctmt`).
pub fn format_data_multiline_commas(src: &str, config: &PrinterConfig) -> String {
    format_multiline_commas_with(
        src,
        config,
        parse_cst_data_file,
        parse_data_document,
        |_, _| {},
    )
}

fn format_multiline_commas_with<T, E>(
    src: &str,
    config: &PrinterConfig,
    parse_cst_fn: fn(&str) -> SyntaxNode,
    parse_ast_fn: fn(&str) -> Result<T, E>,
    collect_raw: fn(&T, &mut Vec<(usize, usize)>),
) -> String
where
    T: PartialEq,
{
    let Some(style) = config.format.tuple_multiline_comma else {
        return src.to_string();
    };
    let Ok(doc) = parse_ast_fn(src) else {
        return src.to_string();
    };

    let mut raw_spans = Vec::new();
    collect_raw(&doc, &mut raw_spans);

    let root = parse_cst_fn(src);
    let mut edits = Vec::new();
    for node in root.descendants() {
        if !matches!(node.kind(), K::ARGS | K::META | K::SCOPE)
            || !is_formattable_tuple_group(&node)
        {
            continue;
        }
        let start = usize::from(node.text_range().start());
        if raw_spans.iter().any(|&(s, e)| start >= s && start < e) {
            continue;
        }
        collect_group_edits(&node, style, &mut edits);
    }

    if edits.is_empty() {
        return src.to_string();
    }

    edits.sort_by_key(|(start, end, _)| (*start, *end));
    apply_keeping(src, edits, parse_ast_fn).unwrap_or_else(|| src.to_string())
}

fn collect_group_edits(group: &SyntaxNode, style: MultilineComma, edits: &mut Vec<Edit>) {
    let (open_kind, close_kind) = match group.kind() {
        K::ARGS => (K::L_PAREN, K::R_PAREN),
        K::META | K::SCOPE => (K::L_BRACE, K::R_BRACE),
        _ => return,
    };
    if group
        .children()
        .any(|c| matches!(c.kind(), K::ERROR | K::TOO_DEEP))
    {
        return;
    }

    let elements: Vec<SyntaxElement> = group.children_with_tokens().collect();
    let Some(open_idx) = elements.iter().position(|el| el.kind() == open_kind) else {
        return;
    };
    let Some(close_idx) = elements
        .iter()
        .rposition(|el| el.kind() == close_kind)
        .filter(|&idx| idx > open_idx)
    else {
        return;
    };

    let inner = &elements[open_idx + 1..close_idx];
    if !inner.iter().any(|el| el.kind() == K::NEWLINE) {
        return;
    }

    let mut groups: Vec<(SyntaxNode, Vec<SyntaxElement>)> = Vec::new();
    for el in inner {
        match el {
            SyntaxElement::Node(n)
                if matches!(n.kind(), K::NAMED_ENTRY | K::POSITIONAL_ENTRY | K::SCOPE) =>
            {
                groups.push((n.clone(), Vec::new()));
            }
            _ => {
                if let Some((_, between)) = groups.last_mut() {
                    between.push(el.clone());
                }
            }
        }
    }

    let total = groups.len();
    if total == 0 {
        return;
    }

    for (i, (entry, between)) in groups.iter().enumerate() {
        let has_newline_after = between.iter().any(|el| el.kind() == K::NEWLINE);
        let is_same_line_separator = i + 1 < total && !has_newline_after;
        let want_comma = is_same_line_separator || style.trailing_for(i, total);

        let commas: Vec<SyntaxToken> = between
            .iter()
            .filter_map(|el| el.as_token().filter(|t| t.kind() == K::COMMA).cloned())
            .collect();

        if want_comma {
            if commas.is_empty()
                && !entry_ends_with_pipe(entry)
                && let Some(pos) = last_non_trivia_end(entry)
            {
                edits.push((pos, pos, ",".to_string()));
            }
        } else if !commas.is_empty() {
            collect_comma_removals(entry, between, &commas, edits);
        }
    }
}

fn collect_comma_removals(
    entry: &SyntaxNode,
    between: &[SyntaxElement],
    commas: &[SyntaxToken],
    edits: &mut Vec<Edit>,
) {
    for (idx, comma) in commas.iter().enumerate() {
        let comma_start = usize::from(comma.text_range().start());
        let comma_end = usize::from(comma.text_range().end());
        let mut remove_start = comma_start;

        // Absorb horizontal whitespace immediately before the first comma when it sits directly
        // on the entry's line (either as the last token of `entry` or before the comma in
        // `between`, never indentation after a newline).
        if idx == 0
            && let Some(pos_in_between) = between.iter().position(|el| {
                el.as_token()
                    .is_some_and(|t| t.text_range() == comma.text_range())
            })
        {
            if pos_in_between > 0
                && let Some(prev_ws) = between[pos_in_between - 1]
                    .as_token()
                    .filter(|t| t.kind() == K::WHITESPACE)
            {
                let preceded_by_newline =
                    pos_in_between >= 2 && between[pos_in_between - 2].kind() == K::NEWLINE;
                if !preceded_by_newline {
                    remove_start = usize::from(prev_ws.text_range().start());
                }
            } else if pos_in_between == 0
                && let Some(trailing_ws) = entry.last_token().filter(|t| t.kind() == K::WHITESPACE)
            {
                remove_start = usize::from(trailing_ws.text_range().start());
            }
        }

        edits.push((remove_start, comma_end, String::new()));
    }
}

fn last_non_trivia(entry: &SyntaxNode) -> Option<SyntaxElement> {
    entry
        .children_with_tokens()
        .filter(|el| !el.kind().is_trivia())
        .last()
}

fn last_non_trivia_end(entry: &SyntaxNode) -> Option<usize> {
    last_non_trivia(entry).map(|el| usize::from(el.text_range().end()))
}

fn entry_ends_with_pipe(entry: &SyntaxNode) -> bool {
    if entry.kind() == K::CONTENT {
        return entry.first_token().is_some_and(|t| t.kind() == K::PIPE);
    }
    last_non_trivia(entry)
        .and_then(|el| el.into_node())
        .is_some_and(|node| entry_ends_with_pipe(&node))
}

#[cfg(test)]
mod tests {
    use super::*;
    use tomet_config::FormatConfig;

    fn formatted(style: MultilineComma, src: &str) -> String {
        let config = PrinterConfig {
            format: FormatConfig {
                tuple_multiline_comma: Some(style),
                ..Default::default()
            },
            ..Default::default()
        };
        let out = format_multiline_commas(src, &config);
        assert_eq!(
            parse_document(&out).unwrap(),
            parse_document(src).unwrap(),
            "changed the document: {out:?}"
        );
        assert_eq!(
            format_multiline_commas(&out, &config),
            out,
            "not idempotent: {out:?}"
        );
        out
    }

    #[test]
    fn unset_returns_source_unchanged() {
        let src = "::format(\n  a: 1,\n  b: 2\n)\n";
        assert_eq!(format_multiline_commas(src, &PrinterConfig::default()), src);
    }

    #[test]
    fn formats_never_between_and_always_on_maps_and_sequences() {
        let src =
            "::meta(\n  a: 1,\n  b: 2\n  c: (x, y,)\n)\n\n@tags(\n  one\n  two,\n  three,\n)\n";
        assert_eq!(
            formatted(MultilineComma::Never, src),
            "::meta(\n  a: 1\n  b: 2\n  c: (x, y,)\n)\n\n@tags(\n  one\n  two\n  three\n)\n"
        );
        assert_eq!(
            formatted(MultilineComma::Between, src),
            "::meta(\n  a: 1,\n  b: 2,\n  c: (x, y,)\n)\n\n@tags(\n  one,\n  two,\n  three\n)\n"
        );
        assert_eq!(
            formatted(MultilineComma::Always, src),
            "::meta(\n  a: 1,\n  b: 2,\n  c: (x, y,),\n)\n\n@tags(\n  one,\n  two,\n  three,\n)\n"
        );
    }

    #[test]
    fn single_line_empty_and_hugging_groups_are_untouched() {
        for src in [
            "::meta(a: 1, b: 2)\n",
            "::meta()\n",
            "::meta(\n)\n",
            "::meta(\n  // only a comment\n)\n",
            "::meta(s: \"line1\\nline2\")\n",
            "::meta(a: (\n  x: 1\n))\n",
        ] {
            for style in MultilineComma::ALL {
                let out = formatted(style, src);
                if src == "::meta(a: (\n  x: 1\n))\n" && style == MultilineComma::Always {
                    assert_eq!(out, "::meta(a: (\n  x: 1,\n))\n");
                } else {
                    assert_eq!(out, src, "{style:?} altered {src:?}");
                }
            }
        }
    }

    #[test]
    fn preserves_same_line_comments_and_standalone_comments() {
        let no_commas = "\
::meta(
  a: 1 // first
  // middle note
  b: 2 /* block */
  c: 3 // last
)
";
        let with_all_commas = "\
::meta(
  a: 1, // first
  // middle note
  b: 2, /* block */
  c: 3, // last
)
";
        let with_between_commas = "\
::meta(
  a: 1, // first
  // middle note
  b: 2, /* block */
  c: 3 // last
)
";
        assert_eq!(
            formatted(MultilineComma::Always, no_commas),
            with_all_commas
        );
        assert_eq!(
            formatted(MultilineComma::Between, no_commas),
            with_between_commas
        );
        assert_eq!(formatted(MultilineComma::Never, with_all_commas), no_commas);
        // Trailing space before a removed comma is also cleaned up.
        assert_eq!(
            formatted(
                MultilineComma::Never,
                "::meta(\n  a: 1 , // note\n  b: 2\n)\n"
            ),
            "::meta(\n  a: 1 // note\n  b: 2\n)\n"
        );
    }

    #[test]
    fn preserves_required_same_line_separators_inside_multiline_groups() {
        let src = "::format(\n  a: 1, b: 2\n  c: 3,\n)\n";
        assert_eq!(
            formatted(MultilineComma::Never, src),
            "::format(\n  a: 1, b: 2\n  c: 3\n)\n"
        );
        assert_eq!(
            formatted(MultilineComma::Between, src),
            "::format(\n  a: 1, b: 2,\n  c: 3\n)\n"
        );
        assert_eq!(
            formatted(MultilineComma::Always, src),
            "::format(\n  a: 1, b: 2,\n  c: 3,\n)\n"
        );
    }

    #[test]
    fn formats_nested_groups_and_connects_and_holes() {
        let src = "\
::format(
  element: (
    callout: (
      style: (
        content: block
      )
    )
  )
)

@card(
  a: 1
)::meta(
  b: 2
)

<?matcher(
  x: 1
  y: 2
)>
";
        assert_eq!(
            formatted(MultilineComma::Always, src),
            "\
::format(
  element: (
    callout: (
      style: (
        content: block,
      ),
    ),
  ),
)

@card(
  a: 1,
)::meta(
  b: 2,
)

<?matcher(
  x: 1,
  y: 2,
)>
"
        );
        assert_eq!(
            formatted(MultilineComma::Between, src),
            "\
::format(
  element: (
    callout: (
      style: (
        content: block
      )
    )
  )
)

@card(
  a: 1
)::meta(
  b: 2
)

<?matcher(
  x: 1,
  y: 2
)>
"
        );
    }

    #[test]
    fn excludes_raw_code_blocks_interpolations_type_seats_and_errors() {
        let src = "\
```tmt
::meta(
  a: 1
  b: 2
)
```

@raw[
fn f(
  a: 1
  b: 2
)
]

@memo[
```tmt
@foo(
  a: 1
  b: 2
)
```
]

$fn(
  a,
  b
)

<$enum(
  one,
  two
)>

{$ (
  1,
  2
) }
";
        for style in MultilineComma::ALL {
            assert_eq!(formatted(style, src), src, "{style:?}");
        }

        let invalid = "::meta(\n  a: 1\n  b: 2\n";
        let config = PrinterConfig {
            format: FormatConfig {
                tuple_multiline_comma: Some(MultilineComma::Always),
                ..Default::default()
            },
            ..Default::default()
        };
        assert_eq!(format_multiline_commas(invalid, &config), invalid);
    }

    #[test]
    fn skips_pipe_content_entries() {
        let src = "::meta(\n  about: | One rule.\n  next: 1\n)\n";
        assert_eq!(
            formatted(MultilineComma::Always, src),
            "::meta(\n  about: | One rule.\n  next: 1,\n)\n"
        );
    }

    #[test]
    fn formats_multiline_commas_around_and_inside_scopes_and_value_data() {
        let src = "::constructor(\n  git {\n    a: 1\n    nested {\n      x: 10\n    }\n  }\n  ui {\n    b: 2\n  }\n)\n";
        let always_want = "::constructor(\n  git {\n    a: 1,\n    nested {\n      x: 10,\n    },\n  },\n  ui {\n    b: 2,\n  },\n)\n";
        assert_eq!(formatted(MultilineComma::Always, src), always_want);
        assert_eq!(formatted(MultilineComma::Never, always_want), src);
        assert_eq!(
            formatted(MultilineComma::Between, src),
            "::constructor(\n  git {\n    a: 1,\n    nested {\n      x: 10\n    }\n  },\n  ui {\n    b: 2\n  }\n)\n"
        );

        let value_data_src = "::blueprint(memo){\n  version: \"1.0\"\n  ui {\n    theme: dark\n    compact: true\n  }\n}\n";
        let value_data_always = "::blueprint(memo){\n  version: \"1.0\",\n  ui {\n    theme: dark,\n    compact: true,\n  },\n}\n";
        assert_eq!(
            formatted(MultilineComma::Always, value_data_src),
            value_data_always
        );
        assert_eq!(
            formatted(MultilineComma::Never, value_data_always),
            value_data_src
        );
    }

    #[test]
    fn formats_multiline_commas_in_data_files() {
        let ctmt = "\
::meta(
  id: demo
  ui {
    theme: dark
  }
)

book {
  title: \"Guide\"
  output {
    format: enum(html, 1)
    minify: true
  }
}
";
        let format_data = |style: MultilineComma, input: &str| {
            let config = PrinterConfig {
                format: FormatConfig {
                    tuple_multiline_comma: Some(style),
                    ..Default::default()
                },
                ..Default::default()
            };
            let out = format_data_multiline_commas(input, &config);
            assert_eq!(
                parse_data_document(&out).unwrap(),
                parse_data_document(input).unwrap(),
                "changed data file: {out:?}"
            );
            assert_eq!(format_data_multiline_commas(&out, &config), out);
            out
        };

        let always = format_data(MultilineComma::Always, ctmt);
        assert_eq!(
            always,
            "\
::meta(
  id: demo,
  ui {
    theme: dark,
  },
)

book {
  title: \"Guide\",
  output {
    format: enum(html, 1),
    minify: true,
  },
}
"
        );
        assert_eq!(format_data(MultilineComma::Never, &always), ctmt);
        assert_eq!(
            format_data(MultilineComma::Between, ctmt),
            "\
::meta(
  id: demo,
  ui {
    theme: dark
  }
)

book {
  title: \"Guide\",
  output {
    format: enum(html, 1),
    minify: true
  }
}
"
        );
    }
}
