//! Expressions: `{$ expr }`, `$(ref)`, and `$name(args)`.
//!
//! Every `$` expression is a standalone `EXPR` node in the CST — never wrapped in
//! `BLOCK_NEXUS` or `INLINE_NEXUS`. When an expression stands alone on its line with
//! no following line folding into it, `EXPR` sits directly as a block under `ROOT`,
//! `SECTION`, or `CONTENT`; otherwise it stands inline inside `PARAGRAPH` (or `BODY`),
//! or inside a value container (`ARGS`, `META`, `SCOPE`, cotomet `ROOT`).

use super::CstParser;
use super::prose::InlineStop;
use tomet_cst::SyntaxKind as K;

impl<'a, 't> CstParser<'a, 't> {
    /// Is there a `{$` at `i`, the opening of `{$ expr }`? The brace and the mark touch.
    pub(super) fn gate_at(&self, i: usize) -> bool {
        self.kind_at(i) == Some(K::L_BRACE) && self.kind_at(i + 1) == Some(K::DOLLAR)
    }

    /// Does a `$` expression (`{$ expr }`, `$(ref)`, or `$name(args)`) start at `i`?
    pub(super) fn is_expr_at(&self, i: usize) -> bool {
        match self.kind_at(i) {
            // `{$ expr }`: the brace and the mark touch, so a meta group that begins with a `$`
            // expression (`{ $f(x) }`) is still a meta group.
            Some(K::L_BRACE) => self.gate_at(i),
            // `$(ref)` and `$name(args)`.
            Some(K::DOLLAR) => {
                self.kind_at(i + 1) == Some(K::L_PAREN)
                    || (self.name_at(i + 1)
                        && self.kind_at(i + 1 + self.name_tokens_at(i + 1)) == Some(K::L_PAREN))
            }
            _ => false,
        }
    }

    /// Parses a standalone `EXPR` node at the cursor if one starts here.
    pub(super) fn try_parse_expr(&mut self) -> bool {
        if !self.is_expr_at(self.pos) {
            return false;
        }
        self.parse_expr();
        true
    }

    /// A line that opens with a `$` expression. If it stands alone on its line (or is the sole
    /// item of a `[content]` group / `|` run) and the next line does not fold into it, the `EXPR`
    /// node stands directly as a block; otherwise it becomes the first inline of a `PARAGRAPH`.
    pub(super) fn parse_expr_line(&mut self) {
        if !self.is_expr_at(self.pos) {
            self.parse_paragraph();
            return;
        }
        let start = self.builder.checkpoint();
        self.parse_expr();
        let after = self.past_blanks(self.pos);
        let at_line_end = self.kind_at(after).is_none_or(|k| k == K::NEWLINE)
            || (self.in_bracket && self.kind_at(after) == Some(K::R_BRACKET))
            || self
                .run_ends
                .last()
                .is_some_and(|&end| self.kind_at(after).is_some() && self.start_of(after) >= end);
        if at_line_end && !self.next_line_folds(after) {
            return;
        }
        self.builder.start_node_at(start, K::PARAGRAPH.into());
        self.parse_inline(InlineStop::Paragraph);
        self.builder.finish_node();
    }

    /// Parses `{$ expr }`, `$(ref)`, or `$name(args)` as one `EXPR` node.
    ///
    /// - `{$ expr }` and `$(ref)` close at the bracket that matches the one they opened, counting
    ///   only that pair: braces for `{$ ... }`, parentheses for `$( ... )`. A bracket of the other
    ///   pair is just a character of the expression, so an unclosed `(` in `{$ (a }` does not
    ///   swallow the `}`, and a stray `}` in `$( ... )` closes nothing. A `"..."` string never
    ///   closes anything.
    /// - `$name(args)` holds a `SIGIL` (`$name`) and an `ARGS` (`(args)`) directly under `EXPR`.
    pub(super) fn parse_expr(&mut self) {
        if self.gate_at(self.pos)
            || (self.current_kind() == Some(K::DOLLAR)
                && self.kind_at(self.pos + 1) == Some(K::L_PAREN))
        {
            self.parse_bracketed_expr();
        } else {
            self.builder.start_node(K::EXPR.into());
            self.parse_sigil();
            self.parse_args_group();
            self.builder.finish_node();
        }
    }

    fn parse_bracketed_expr(&mut self) {
        let (open, close) = if self.gate_at(self.pos) {
            (K::L_BRACE, K::R_BRACE)
        } else {
            (K::L_PAREN, K::R_PAREN)
        };
        self.builder.start_node(K::EXPR.into());
        self.bump(); // '{' or '$'
        self.bump(); // '$' or '('
        let mut depth = 1usize;
        while let Some(k) = self.current_kind() {
            match k {
                k if k == open => depth += 1,
                k if k == close => {
                    depth -= 1;
                    if depth == 0 {
                        self.bump();
                        break;
                    }
                }
                K::QUOTE => {
                    self.bump_string_literal();
                    continue;
                }
                _ => {}
            }
            self.bump();
        }
        self.builder.finish_node();
    }
}
