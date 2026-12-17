//! Content written without brackets: a `|` run.

/// Lays `lines` out as a `|` run, the spelling of `[content]` without brackets: each line after
/// a `| ` marker, the markers of the lines after the first at `pad` -- the column of the first
/// `|`, so the run continues -- and an empty line as a `|` alone, which parts two paragraphs
/// where a blank line would end the run.
///
/// The marker reads as white space, so the lines keep their indentation relative to one another,
/// as they do between brackets. Content of no line is a `|` alone.
///
/// ```text
/// | one
/// | two
/// |
/// | next paragraph
/// ```
pub fn pipe_run<S: AsRef<str>>(lines: &[S], pad: &str) -> String {
    let mut out = String::new();
    for (index, line) in lines.iter().enumerate() {
        if index > 0 {
            out.push('\n');
            out.push_str(pad);
        }
        let line = line.as_ref();
        out.push('|');
        if !line.is_empty() {
            out.push(' ');
            out.push_str(line);
        }
    }
    if out.is_empty() {
        out.push('|');
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_line_after_a_marker_in_the_first_ones_column() {
        assert_eq!(
            pipe_run(&["one", "  two", "", "three"], "      "),
            "| one\n      |   two\n      |\n      | three"
        );
    }

    #[test]
    fn content_of_no_line_or_one_line() {
        assert_eq!(pipe_run::<&str>(&[], "  "), "|");
        assert_eq!(pipe_run(&["one"], "  "), "| one");
    }
}
