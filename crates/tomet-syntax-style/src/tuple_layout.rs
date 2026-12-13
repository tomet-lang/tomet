//! How a `(...)` tuple is laid out across lines.

use unicode_width::UnicodeWidthStr;

/// The layout mode name selected in configuration (`tuple.layout`).
///
/// Separate from [`TupleLayout`] so configuration layers can override `tuple.layout`,
/// `tuple.max_width`, and `tuple.expand_nested` independently without carrying dummy
/// defaults inside the mode enum.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TupleLayoutMode {
    /// Always write on a single line: `(a, b, c: 1)`.
    Inline,
    /// Expand every non-empty tuple onto multiple lines (empty `()` always stays `()`).
    Always,
    /// Expand when the single-line form exceeds `max_width` or contains a nested container.
    #[default]
    Auto,
}

impl TupleLayoutMode {
    /// Every alternative in the order presented to people.
    pub const ALL: [TupleLayoutMode; 3] = [
        TupleLayoutMode::Inline,
        TupleLayoutMode::Always,
        TupleLayoutMode::Auto,
    ];

    /// The canonical configuration name for this layout mode.
    pub const fn name(self) -> &'static str {
        match self {
            TupleLayoutMode::Inline => "inline",
            TupleLayoutMode::Always => "always",
            TupleLayoutMode::Auto => "auto",
        }
    }

    /// Parse a layout mode name (`"inline"`, `"always"`, `"auto"`).
    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|m| m.name() == name)
    }
}

/// Resolved layout policy controlling how a `(...)` tuple (and optionally call/element
/// arguments) is laid out across lines. All variants read back as the same document.
///
/// ```text
/// Inline                       Always / Auto (when expanded)
/// tags: (a, b)                 tags: (
///                                a
///                                b
///                              )
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TupleLayout {
    /// Always write on a single line: `(a, b, c: 1)`.
    Inline,
    /// Expand every non-empty tuple onto multiple lines (empty `()` always stays `()`).
    Always,
    /// Expand when the single-line form would exceed `max_width` display columns,
    /// or (when `expand_nested` is `true`) when the tuple contains a nested tuple or scope.
    Auto {
        /// Maximum display column width before expanding onto multiple lines.
        max_width: usize,
        /// Expand regardless of width when any child is itself a tuple or scope.
        expand_nested: bool,
    },
}

impl Default for TupleLayout {
    fn default() -> Self {
        Self::auto()
    }
}

impl TupleLayout {
    /// Default maximum line width for [`TupleLayout::Auto`].
    pub const DEFAULT_MAX_WIDTH: usize = 80;

    /// Default [`TupleLayout::Auto`] preset (`max_width = 80`, `expand_nested = true`).
    pub const fn auto() -> Self {
        Self::Auto {
            max_width: Self::DEFAULT_MAX_WIDTH,
            expand_nested: true,
        }
    }

    /// Resolve a [`TupleLayoutMode`] with optional `max_width` and `expand_nested` overrides.
    pub const fn from_mode(
        mode: TupleLayoutMode,
        max_width: Option<usize>,
        expand_nested: Option<bool>,
    ) -> Self {
        match mode {
            TupleLayoutMode::Inline => TupleLayout::Inline,
            TupleLayoutMode::Always => TupleLayout::Always,
            TupleLayoutMode::Auto => TupleLayout::Auto {
                max_width: match max_width {
                    Some(w) => w,
                    None => Self::DEFAULT_MAX_WIDTH,
                },
                expand_nested: match expand_nested {
                    Some(b) => b,
                    None => true,
                },
            },
        }
    }

    /// The [`TupleLayoutMode`] corresponding to this resolved layout.
    pub const fn mode(self) -> TupleLayoutMode {
        match self {
            TupleLayout::Inline => TupleLayoutMode::Inline,
            TupleLayout::Always => TupleLayoutMode::Always,
            TupleLayout::Auto { .. } => TupleLayoutMode::Auto,
        }
    }

    /// The canonical configuration name for this layout mode.
    pub const fn name(self) -> &'static str {
        self.mode().name()
    }

    /// Parse a layout mode name (`"inline"`, `"always"`, `"auto"`).
    pub fn from_name(name: &str) -> Option<Self> {
        TupleLayoutMode::from_name(name).map(|mode| Self::from_mode(mode, None, None))
    }

    /// Whether a non-empty tuple with the given single-line total `line_width` (in display
    /// columns, including leading indentation and key prefix) and `has_nested` flag should
    /// be expanded onto multiple lines.
    pub const fn should_expand(self, line_width: usize, has_nested: bool) -> bool {
        match self {
            TupleLayout::Inline => false,
            TupleLayout::Always => true,
            TupleLayout::Auto {
                max_width,
                expand_nested,
            } => (expand_nested && has_nested) || line_width > max_width,
        }
    }

    /// Display column width of a single-line string (using Unicode East Asian Width).
    pub fn display_width(s: &str) -> usize {
        UnicodeWidthStr::width(s)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip_names_and_modes() {
        for mode in TupleLayoutMode::ALL {
            assert_eq!(TupleLayoutMode::from_name(mode.name()), Some(mode));
        }
        assert_eq!(TupleLayoutMode::from_name("unknown"), None);

        assert_eq!(TupleLayout::default(), TupleLayout::auto());
        assert_eq!(
            TupleLayout::from_mode(TupleLayoutMode::Auto, Some(60), Some(false)),
            TupleLayout::Auto {
                max_width: 60,
                expand_nested: false,
            }
        );
        assert_eq!(TupleLayout::from_name("inline"), Some(TupleLayout::Inline));
        assert_eq!(TupleLayout::from_name("always"), Some(TupleLayout::Always));
        assert_eq!(TupleLayout::from_name("auto"), Some(TupleLayout::auto()));
        assert_eq!(TupleLayout::from_name("unknown"), None);
    }

    #[test]
    fn should_expand_decisions() {
        assert!(!TupleLayout::Inline.should_expand(200, true));
        assert!(TupleLayout::Always.should_expand(5, false));

        let auto = TupleLayout::Auto {
            max_width: 40,
            expand_nested: true,
        };
        assert!(!auto.should_expand(40, false));
        assert!(auto.should_expand(41, false));
        assert!(auto.should_expand(10, true));

        let auto_no_nested = TupleLayout::Auto {
            max_width: 40,
            expand_nested: false,
        };
        assert!(!auto_no_nested.should_expand(10, true));
        assert!(auto_no_nested.should_expand(41, true));
    }

    #[test]
    fn display_width_counts_wide_chars() {
        assert_eq!(TupleLayout::display_width("abc"), 3);
        assert_eq!(TupleLayout::display_width("日誌"), 4);
    }
}
