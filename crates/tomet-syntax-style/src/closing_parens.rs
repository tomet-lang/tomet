//! How consecutive standalone closing `)` lines of nested `(...)` groups are collapsed.

use std::fmt;

/// How consecutive standalone closing `)` lines of nested `(...)` groups are collapsed onto a
/// single line by `map.collapse_closing_parens`. Both spellings read back as the same document.
///
/// ```text
/// Tight        Aligned
/// ))))         ) ) ) )
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClosingParens {
    /// Collapse onto one line without spaces (`))))`), at the outermost closing `)` indentation.
    Tight,
    /// Collapse onto one line with spaces (`) ) ) )`), placing each `)` at its nesting
    /// indentation column.
    Aligned,
}

impl ClosingParens {
    /// Every alternative in the order presented to people.
    pub const ALL: [ClosingParens; 2] = [ClosingParens::Tight, ClosingParens::Aligned];

    /// The name a configuration setting writes it by.
    pub fn name(self) -> &'static str {
        match self {
            ClosingParens::Tight => "tight",
            ClosingParens::Aligned => "aligned",
        }
    }

    /// The variant a setting value stands for.
    pub fn from_name(name: &str) -> Option<ClosingParens> {
        match name {
            "tight" => Some(ClosingParens::Tight),
            "aligned" | "spaced" => Some(ClosingParens::Aligned),
            _ => None,
        }
    }
}

impl fmt::Display for ClosingParens {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip_names() {
        for variant in ClosingParens::ALL {
            assert_eq!(ClosingParens::from_name(variant.name()), Some(variant));
            assert_eq!(variant.to_string(), variant.name());
        }
        assert_eq!(
            ClosingParens::from_name("spaced"),
            Some(ClosingParens::Aligned)
        );
        assert_eq!(ClosingParens::from_name("unknown"), None);
    }
}
