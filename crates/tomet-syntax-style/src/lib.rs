//! The choices the grammar offers among spellings that read back as the same document.
//!
//! Where [`tomet-spelling`](../tomet_spelling/index.html) states what the parser reads from a
//! given text, this crate names the alternatives the grammar leaves open. It holds which
//! alternatives exist and which constructs they apply to, never which one is chosen: that is
//! `tomet-config`'s, and writing it out is the formatter's.
//!
//! - [`GroupOrder`]: in which order an element writes its `(args)` and `[content]` groups.
//! - [`ParagraphSeparator`]: how one paragraph is set off from the next, and
//!   [`stands_like_a_paragraph`], the constructs that choice applies to.
//! - [`ValueAlignment`]: how the values of consecutive `key: value` lines are lined up.
//! - [`SectionTitleStyle`]: how the title of a section heading is written (`bracketed` or `bare`).
//! - [`BracketSpacing`] and [`ColonSpacing`]: the spaces inside a section heading's brackets and after the
//!   colon of an element's lone `target` argument.
//! - [`GroupLayout`]: how the entries of a `(...)` group are laid out over lines.
//! - [`TupleLayout`]: whether a `(...)` tuple is kept inline or expanded onto multiple lines.
//! - [`MultilineComma`]: how commas are written on the entries of a multi-line `(...)` group.
//! - [`ClosingParens`]: how consecutive standalone closing `)` lines of nested `(...)` groups are collapsed.
//! - [`ContentLayout`]: how content that runs over several lines is laid out between its brackets.
//! - [`pipe_run`]: content written without brackets, as a `|` run.
//! - [`FenceLines`]: how the body lines of a fenced code block are written (`Marked` or `Bare`).

mod align;
mod closing_parens;
mod comma;
mod content;
mod fence;
mod group;
mod group_order;
mod pipe_run;
mod section;
mod separator;
mod spacing;
mod tuple_layout;

pub use align::ValueAlignment;
pub use closing_parens::ClosingParens;
pub use comma::MultilineComma;
pub use content::ContentLayout;
pub use fence::FenceLines;
pub use group::GroupLayout;
pub use group_order::GroupOrder;
pub use pipe_run::pipe_run;
pub use section::SectionTitleStyle;
pub use separator::{ParagraphSeparator, stands_like_a_paragraph};
pub use spacing::{BracketSpacing, ColonSpacing};
pub use tuple_layout::{TupleLayout, TupleLayoutMode};
