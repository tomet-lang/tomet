//! How the content of an element or an item that runs over several lines is laid out.

/// How the content of an element or an item that runs over several lines is laid out: between its
/// brackets, or without them as a `|` run. Every layout reads back as the same document.
///
/// The content `one`, `two`, with the content padded by `  ` and the closing bracket not:
///
/// ```text
/// Expanded    Block      Box        Pipe
/// [           [ one      [ one      | one
///   one         two        two ]    | two
///   two       ]
/// ]
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ContentLayout {
    /// `[` alone on its line, each line of content under it, and `]` on a line of its own.
    Expanded,
    /// The first line of content after `[ `, the others under it, and `]` on a line of its own.
    Block,
    /// The first line of content after `[ `, the others under it, and ` ]` closing the last.
    Box,
    /// No brackets: a `|` run ([`pipe_run`](crate::pipe_run)), each line after a `| ` marker in
    /// the column the opening bracket would stand in. A run takes the rest of its last line, so
    /// whatever its owner writes after its content (`{...}`, `#(id)`, a connect) is written before
    /// it instead.
    Pipe,
}

impl ContentLayout {
    /// Every layout, in the order they are listed to people.
    pub const ALL: [ContentLayout; 4] = [
        ContentLayout::Expanded,
        ContentLayout::Block,
        ContentLayout::Box,
        ContentLayout::Pipe,
    ];

    /// The name a setting writes it by.
    pub fn name(self) -> &'static str {
        match self {
            ContentLayout::Expanded => "expanded",
            ContentLayout::Block => "block",
            ContentLayout::Box => "box",
            ContentLayout::Pipe => "pipe",
        }
    }

    /// The layout a name stands for.
    pub fn from_name(name: &str) -> Option<ContentLayout> {
        ContentLayout::ALL
            .into_iter()
            .find(|layout| layout.name() == name)
    }

    /// The text from `[` to `]` that lays `lines` out. The lines after the first stand at `pad`, and
    /// the `]` of `Expanded` and `Block` at `close`. `Box` closes inline at the end of the last line,
    /// so `close` does not apply to it. Content of no line or of one line is written `[ ]` and
    /// `[ one ]` by `Block` and `Box`.
    ///
    /// `Pipe` writes the `|` run instead, its later markers two columns left of `pad` -- under the
    /// first marker, which stands where the opening bracket would -- and `close` does not apply.
    ///
    /// For the common layouts, prefer [`render_element`](Self::render_element) or
    /// [`render_item`](Self::render_item).
    pub fn render<S: AsRef<str>>(self, lines: &[S], pad: &str, close: &str) -> String {
        let mut out = String::from("[");
        match (self, lines) {
            (ContentLayout::Pipe, _) => {
                return crate::pipe_run(lines, pad.get(pad.len().min(2)..).unwrap_or(""));
            }
            (ContentLayout::Expanded, _) => {
                out.push('\n');
                for line in lines {
                    out.push_str(&format!("{pad}{}\n", line.as_ref()));
                }
                out.push_str(close);
                out.push(']');
            }
            (_, []) => out.push_str(" ]"),
            (_, [only]) => out.push_str(&format!(" {} ]", only.as_ref())),
            (ContentLayout::Block, [first, rest @ ..]) => {
                out.push_str(&format!(" {}\n", first.as_ref()));
                for line in rest {
                    out.push_str(&format!("{pad}{}\n", line.as_ref()));
                }
                out.push_str(close);
                out.push(']');
            }
            (ContentLayout::Box, [first, rest @ ..]) => {
                out.push_str(&format!(" {}", first.as_ref()));
                for line in rest {
                    out.push_str(&format!("\n{pad}{}", line.as_ref()));
                }
                out.push_str(" ]");
            }
        }
        out
    }

    /// Lays `lines` out for a block element (such as a callout) standing at `base`: content lines
    /// stand two spaces deeper, and the closing bracket of `Expanded` and `Block` at `base`.
    pub fn render_element<S: AsRef<str>>(self, lines: &[S], base: &str) -> String {
        self.render(lines, &format!("{base}  "), base)
    }

    /// Lays `lines` out for a list item whose content and closing bracket stand under `pad`.
    pub fn render_item<S: AsRef<str>>(self, lines: &[S], pad: &str) -> String {
        self.render(lines, pad, pad)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_layout_is_laid_out_as_drawn() {
        let lines = ["one", "two"];
        assert_eq!(
            ContentLayout::Expanded.render(&lines, "  ", ""),
            "[\n  one\n  two\n]"
        );
        assert_eq!(
            ContentLayout::Block.render(&lines, "  ", ""),
            "[ one\n  two\n]"
        );
        assert_eq!(
            ContentLayout::Box.render(&lines, "  ", ""),
            "[ one\n  two ]"
        );
    }

    #[test]
    fn the_closing_bracket_stands_where_it_is_told_to() {
        let lines = ["one", "two"];
        assert_eq!(
            ContentLayout::Expanded.render(&lines, "    ", "  "),
            "[\n    one\n    two\n  ]"
        );
        assert_eq!(
            ContentLayout::Block.render(&lines, "    ", "  "),
            "[ one\n    two\n  ]"
        );
    }

    #[test]
    fn render_element_and_item_place_brackets_correctly() {
        let lines = ["one", "two"];
        assert_eq!(
            ContentLayout::Block.render_element(&lines, "  "),
            ContentLayout::Block.render(&lines, "    ", "  ")
        );
        assert_eq!(
            ContentLayout::Box.render_item(&lines, "    "),
            ContentLayout::Box.render(&lines, "    ", "    ")
        );
    }

    #[test]
    fn content_of_no_line_or_one_line() {
        assert_eq!(
            ContentLayout::Expanded.render::<&str>(&[], "  ", ""),
            "[\n]"
        );
        assert_eq!(
            ContentLayout::Expanded.render(&["one"], "  ", ""),
            "[\n  one\n]"
        );
        for layout in [ContentLayout::Block, ContentLayout::Box] {
            assert_eq!(layout.render::<&str>(&[], "  ", ""), "[ ]");
            assert_eq!(layout.render(&["one"], "  ", ""), "[ one ]");
        }
    }

    #[test]
    fn a_layout_is_known_by_its_name() {
        for layout in ContentLayout::ALL {
            assert_eq!(ContentLayout::from_name(layout.name()), Some(layout));
        }
        assert_eq!(ContentLayout::from_name("quote"), None);
    }

    #[test]
    fn a_pipe_run_stands_where_the_opening_bracket_would() {
        let lines = ["one", "", "two"];
        assert_eq!(
            ContentLayout::Pipe.render_element(&lines, "  "),
            "| one\n  |\n  | two"
        );
        assert_eq!(
            ContentLayout::Pipe.render_item(&lines, "    "),
            "| one\n  |\n  | two"
        );
        assert_eq!(ContentLayout::from_name("pipe"), Some(ContentLayout::Pipe));
    }
}
