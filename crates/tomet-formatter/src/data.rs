//! Whitespace-hygiene and layout formatting for a standalone cotomet file (`.ctmt`).

use tomet_config::PrinterConfig;

/// Normalizes the whitespace of a `.ctmt` file: LF line endings, no trailing
/// whitespace, runs of blank lines collapsed to one, no leading blank lines,
/// exactly one final newline. Comments stay where they are.
///
/// Text inside a quoted string is data, so it is copied exactly: a newline,
/// trailing spaces or a CR inside `"..."` is part of the value.
///
/// It never changes what the file means. A file that does not parse is
/// returned as it came, since the scan below cannot know where a string
/// starts in text the parser does not accept; so is any result that would
/// read back as a different value.
pub fn format_data_source(src: &str) -> String {
    format_data_source_with_config(src, &PrinterConfig::default())
}

/// Formats a standalone cotomet file (`.ctmt`) by applying configured `::meta` layout
/// (`meta.always_newline`), multi-line comma style (`tuple.multiline_comma`), key-value alignment
/// (`tuple.align_values` / `tuple.max_key_width`, across root entries, scopes, and tuples), and
/// whitespace hygiene ([`format_data_source`]).
///
/// Comments and string literals are preserved verbatim. A file that fails to parse or whose
/// formatted output changes the parsed `File<Value>` is returned unchanged.
pub fn format_data_source_with_config(src: &str, config: &PrinterConfig) -> String {
    let Ok(before) = tomet_ast_parser::parse_data_document(src) else {
        return src.to_string();
    };
    let clean = scan(src);
    let metad = crate::meta::format_data_meta_layout(&clean, config);
    let tupled = crate::tuple::format_data_tuple_layout(&metad, config);
    let commad = crate::comma::format_data_multiline_commas(&tupled, config);
    let aligned = crate::align::format_data_map_alignment(&commad, config);
    let formatted = scan(&aligned);
    match tomet_ast_parser::parse_data_document(&formatted) {
        Ok(after) if after == before => formatted,
        _ => src.to_string(),
    }
}

#[derive(Clone, Copy, PartialEq)]
enum State {
    Normal,
    Comment,
    Quoted,
}

fn scan(src: &str) -> String {
    let mut out = String::with_capacity(src.len());
    let mut state = State::Normal;
    // where the line being written starts in `out`, and whether the line
    // before it was blank (so a second blank one is dropped)
    let mut line_start = 0;
    let mut after_blank = false;
    let mut chars = src.chars().peekable();

    while let Some(c) = chars.next() {
        match state {
            State::Quoted => {
                out.push(c);
                match c {
                    '\\' => {
                        if let Some(escaped) = chars.next() {
                            out.push(escaped);
                            if escaped == '\n' {
                                line_start = out.len();
                            }
                        }
                    }
                    '"' => state = State::Normal,
                    '\n' => line_start = out.len(),
                    _ => {}
                }
            }
            State::Normal | State::Comment => match c {
                '\r' | '\n' => {
                    if c == '\r' && chars.peek() == Some(&'\n') {
                        chars.next();
                    }
                    state = State::Normal;
                    out.truncate(out.trim_end_matches([' ', '\t']).len().max(line_start));
                    if out.len() == line_start {
                        // a blank line: keep one, and none before the first text
                        if after_blank || out.is_empty() {
                            continue;
                        }
                        after_blank = true;
                    } else {
                        after_blank = false;
                    }
                    out.push('\n');
                    line_start = out.len();
                }
                '"' if state == State::Normal => {
                    out.push(c);
                    state = State::Quoted;
                }
                // `//` starts a comment, except in `scheme://`
                '/' if state == State::Normal
                    && chars.peek() == Some(&'/')
                    && !out.ends_with(':') =>
                {
                    out.push(c);
                    state = State::Comment;
                }
                _ => out.push(c),
            },
        }
    }

    let end = out.trim_end_matches([' ', '\t', '\n']).len();
    out.truncate(end);
    if !out.is_empty() {
        out.push('\n');
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_line_endings_trailing_space_blank_runs_and_the_final_newline() {
        let src = "\n\na: 1  \r\n\t\r\n\r\n\r\nb: 2\t\n\n\n";
        assert_eq!(format_data_source(src), "a: 1\n\nb: 2\n");
    }

    #[test]
    fn leaves_a_formatted_file_alone() {
        let src = "// header\n\"tmtroot/a.tmt\": \"../a.tmt\"\n\nm {\n  x: 1\n}\n";
        assert!(tomet_ast_parser::parse_data_document(src).is_ok());
        assert_eq!(format_data_source(src), src);
    }

    #[test]
    fn is_idempotent() {
        let src = "a: 1   \r\n\r\n\r\n// c  \r\nb: \"x  \r\n  y\"   \n\n";
        let once = format_data_source(src);
        assert_eq!(format_data_source(&once), once);
    }

    #[test]
    fn keeps_comments_including_quotes_and_slashes_in_them() {
        let src = "// don't \"quote this  \na: 1\nurl: https://example.com/a//b  \n";
        assert_eq!(
            format_data_source(src),
            "// don't \"quote this\na: 1\nurl: https://example.com/a//b\n"
        );
    }

    #[test]
    fn copies_a_multi_line_string_exactly() {
        // trailing spaces, a CRLF and a blank line are all inside the string
        let src = "a: \"one  \r\n\r\n\r\ntwo\"   \nb: 1\n";
        assert_eq!(
            format_data_source(src),
            "a: \"one  \r\n\r\n\r\ntwo\"\nb: 1\n"
        );
        // an escaped quote does not end the string
        let src = "a: \"x \\\"  \n  y\"  \n";
        assert_eq!(format_data_source(src), "a: \"x \\\"  \n  y\"\n");
    }

    #[test]
    fn never_changes_the_value() {
        for src in [
            "a: 1  \n\n\n  b: (1,  2)   \n",
            "m: (\n  x: 1   \n\n\n  y: \"s  \n  t\"  \n)\n",
            "book {\n  title: \"a\"  \n}\n\nui.markers {\n  enable: true  \n}\n",
            "// only a comment   \n\n\n",
            "\"k  \": \"v \r\n w\"\r\n",
            "",
        ] {
            let before = tomet_ast_parser::parse_data_document(src).unwrap();
            let after = tomet_ast_parser::parse_data_document(&format_data_source(src)).unwrap();
            assert_eq!(before, after, "{src:?}");
        }
    }

    #[test]
    fn declarations_at_the_top_are_formatted_like_the_rest() {
        let src = "::kind(catalog, 2)   \r\n\r\n\r\n::meta(id: x)  \r\n\r\n\"a\": 1   \r\n";
        assert_eq!(
            format_data_source(src),
            "::kind(catalog, 2)\n\n::meta(id: x)\n\n\"a\": 1\n"
        );
        // the value is the same, header included
        let before = tomet_ast_parser::parse_data_document(src).unwrap();
        let after = tomet_ast_parser::parse_data_document(&format_data_source(src)).unwrap();
        assert_eq!(before, after);
    }

    #[test]
    fn a_file_that_does_not_parse_is_returned_as_it_came() {
        for src in [
            "a: \"never closed  \n\n\n",
            "a: 1\na: 2  \n\n\n",
            "stray   \n\n\n",
        ] {
            assert_eq!(format_data_source(src), src);
        }
    }

    #[test]
    fn an_empty_or_comment_less_blank_file_is_empty() {
        assert_eq!(format_data_source(""), "");
        assert_eq!(format_data_source("  \n\n \t\n"), "");
        assert_eq!(format_data_source("// c"), "// c\n");
    }

    #[test]
    fn file_with_expressions_is_formatted() {
        let src = "::macro(vocab: \"x\")   \r\n\r\n\r\nkey: $(macro.vocab)   \r\n";
        assert_eq!(
            format_data_source(src),
            "::macro(vocab: \"x\")\n\nkey: $(macro.vocab)\n"
        );
        let before = tomet_ast_parser::parse_data_document(src).unwrap();
        let after = tomet_ast_parser::parse_data_document(&format_data_source(src)).unwrap();
        assert_eq!(before, after);
    }

    #[test]
    fn formats_ctmt_scopes_alignment_commas_and_meta_scopes() {
        use tomet_config::FormatConfig;
        use tomet_style::{GroupLayout, MultilineComma};

        let src_owned = concat!(
            "::meta(id: shelf, ui { theme: dark })   \n\n\n",
            "book {\n",
            "  title: \"Guide\"  \n",
            "  lang: en\n",
            "  output {\n",
            "    format: enum(html, 1)\n",
            "    minify: true,\n",
            "    nested {\n",
            "      x: 1\n",
            "      longer: 2\n",
            "    }\n",
            "  }\n",
            "  dest: dist\n",
            "}\n",
            "\n",
            "a: 1\n",
            "longer_top: 2\n",
        )
        .replace('\n', "\r\n");
        let src = src_owned.as_str();
        let mut config = PrinterConfig {
            format: FormatConfig {
                tuple_align_values: true,
                tuple_multiline_comma: Some(MultilineComma::Always),
                ..Default::default()
            },
            ..Default::default()
        };
        config.meta.field_layout = Some(GroupLayout::OnePerLine);

        let once = format_data_source_with_config(src, &config);
        let expected = "\
::meta(
  id: shelf,
  ui { theme: dark },
)

book {
  title: \"Guide\",
  lang:  en,
  output {
    format: enum(html, 1),
    minify: true,
    nested {
      x:      1,
      longer: 2,
    },
  },
  dest: dist,
}

a:          1
longer_top: 2
";
        assert_eq!(once, expected);
        assert_eq!(
            tomet_ast_parser::parse_data_document(&once).unwrap(),
            tomet_ast_parser::parse_data_document(src).unwrap()
        );
        assert_eq!(
            format_data_source_with_config(&once, &config),
            once,
            "not idempotent"
        );

        // Switching to Never removes optional commas while keeping alignment.
        config.format.tuple_multiline_comma = Some(MultilineComma::Never);
        let no_commas = format_data_source_with_config(&once, &config);
        assert_eq!(
            no_commas,
            "\
::meta(
  id: shelf
  ui { theme: dark }
)

book {
  title: \"Guide\"
  lang:  en
  output {
    format: enum(html, 1)
    minify: true
    nested {
      x:      1
      longer: 2
    }
  }
  dest: dist
}

a:          1
longer_top: 2
"
        );
        assert_eq!(
            tomet_ast_parser::parse_data_document(&no_commas).unwrap(),
            tomet_ast_parser::parse_data_document(src).unwrap()
        );
        assert_eq!(
            format_data_source_with_config(&no_commas, &config),
            no_commas
        );
    }

    #[test]
    fn formats_ctmt_with_blueprint_type_seat_keys_and_multiline_meta_scopes() {
        use tomet_config::FormatConfig;
        use tomet_style::{GroupLayout, MultilineComma};

        let src = "\
::kind(blueprint)
::blueprint(demo)
::meta(
  id: bp
  ui {
    theme: dark
    compact: true
  }
)
::upstream(<$string(optional: true)>: <$catasto.git>)

book {
  title: <$string(optional: true)>
  id: <$int>
  custom {
    k: <$string>
    longer: <$bool>
  }
}
";
        let mut config = PrinterConfig {
            format: FormatConfig {
                tuple_align_values: true,
                tuple_multiline_comma: Some(MultilineComma::Between),
                ..Default::default()
            },
            ..Default::default()
        };
        config.meta.field_layout = Some(GroupLayout::OnePerLine);

        let once = format_data_source_with_config(src, &config);
        let expected = "\
::kind(blueprint)
::blueprint(demo)
::meta(
  id: bp,
  ui {
    theme:   dark,
    compact: true
  }
)
::upstream(<$string(optional: true)>: <$catasto.git>)

book {
  title: <$string(optional: true)>,
  id:    <$int>,
  custom {
    k:      <$string>,
    longer: <$bool>
  }
}
";
        assert_eq!(once, expected);
        assert_eq!(
            tomet_ast_parser::parse_data_document(&once).unwrap(),
            tomet_ast_parser::parse_data_document(src).unwrap()
        );
        assert_eq!(format_data_source_with_config(&once, &config), once);
    }
}
