//! The entries, scopes and values inside `(...)`, `{...}`, `#(...)` and cotomet roots.

use super::CstParser;
use tomet_cst::SyntaxKind;
use tomet_cst::SyntaxKind as K;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum EntryContext {
    /// Root of `parse_cst_value` or body of a `SCOPE`: accepts `key: value` and `name { ... }`.
    Scope,
    /// Inside `(...)`: accepts `key: value` and positional values; refuses `name { ... }` in cotomet.
    Paren,
    /// Inside `.tmt` `{value}` (or error recovery `{...}`): legacy entry grammar.
    ValueGroup,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum MapKey {
    String,
    Name,
    Simple,
    TypeSeat,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ScopeHead {
    String,
    Name,
}

impl<'a, 't> CstParser<'a, 't> {
    /// Token index immediately past the closing quote of a string literal at `from`,
    /// or `None` if `from` is not a quote or never closes.
    fn quoted_end_token(&self, from: usize) -> Option<usize> {
        let start = self.start_of(from);
        let bytes = self.src.as_bytes();
        if start >= bytes.len() {
            return None;
        }
        let quote = bytes[start];
        let mut cur = start + 1;
        let mut escaped = false;
        let mut closed = false;
        while cur < bytes.len() {
            let b = bytes[cur];
            cur += 1;
            if escaped {
                escaped = false;
            } else if b == b'\\' {
                escaped = true;
            } else if b == quote {
                closed = true;
                break;
            }
        }
        closed.then(|| self.token_at_offset(cur))
    }

    fn map_key_at(&self, from: usize) -> Option<MapKey> {
        match self.raw_kind_at(from)? {
            K::QUOTE => {
                let after = self.quoted_end_token(from)?;
                let colon_tok = self.skip_ws_from(after);
                (self.kind_at(colon_tok) == Some(K::COLON)).then_some(MapKey::String)
            }
            K::INT_NUMBER | K::FLOAT_NUMBER => {
                let colon_tok = self.skip_ws_from(from + 1);
                (self.kind_at(colon_tok) == Some(K::COLON)).then_some(MapKey::Simple)
            }
            K::TRUE_KW | K::FALSE_KW | K::NONE_KW | K::AUTO_KW => {
                let n = self.name_tokens_at(from);
                if n > 1 {
                    let colon_tok = self.skip_ws_from(from + n);
                    (self.kind_at(colon_tok) == Some(K::COLON)).then_some(MapKey::Name)
                } else {
                    let colon_tok = self.skip_ws_from(from + 1);
                    (self.kind_at(colon_tok) == Some(K::COLON)).then_some(MapKey::Simple)
                }
            }
            K::LT => {
                if let Some((tomet_cst::CstSlotMark::TypeSeat, close)) = self.slot_at(from) {
                    let colon_tok = self.skip_ws_from(close + 1);
                    (self.kind_at(colon_tok) == Some(K::COLON)).then_some(MapKey::TypeSeat)
                } else {
                    None
                }
            }
            _ => {
                let n = self.name_tokens_at(from);
                if n > 0 {
                    let colon_tok = self.skip_ws_from(from + n);
                    (self.kind_at(colon_tok) == Some(K::COLON)).then_some(MapKey::Name)
                } else {
                    None
                }
            }
        }
    }

    /// Whether a scope head (`name { ... }` or `"..." { ... }`, excluding `{$ ... }`)
    /// starts at `from`.
    fn scope_head_at(&self, from: usize) -> Option<ScopeHead> {
        match self.raw_kind_at(from)? {
            K::QUOTE => {
                let after = self.quoted_end_token(from)?;
                let brace = self.skip_ws_from(after);
                (self.kind_at(brace) == Some(K::L_BRACE) && !self.gate_at(brace))
                    .then_some(ScopeHead::String)
            }
            _ => {
                let n = self.name_tokens_at(from);
                if n > 0 {
                    let brace = self.skip_ws_from(from + n);
                    (self.kind_at(brace) == Some(K::L_BRACE) && !self.gate_at(brace))
                        .then_some(ScopeHead::Name)
                } else {
                    None
                }
            }
        }
    }

    pub(super) fn parse_entries(&mut self, close: SyntaxKind, ctx: EntryContext) {
        if self.too_deep() {
            let open = if close == K::R_PAREN {
                K::L_PAREN
            } else {
                K::L_BRACE
            };
            self.parse_too_deep_group(open, close);
            return;
        }
        self.depth += 1;
        self.parse_entries_inside(close, ctx);
        self.depth -= 1;
    }

    pub(super) fn parse_data_file_root(&mut self) {
        self.parse_entries_loop(K::ROOT, EntryContext::Scope, true);
    }

    pub(super) fn parse_entries_inside(&mut self, close: SyntaxKind, ctx: EntryContext) {
        self.parse_entries_loop(close, ctx, false);
    }

    fn parse_entries_loop(
        &mut self,
        close: SyntaxKind,
        ctx: EntryContext,
        allow_declarations: bool,
    ) {
        while let Some(k) = self.current_kind() {
            if k == close {
                self.bump();
                break;
            }
            if k.is_trivia() || k == K::COMMA {
                self.bump();
            } else if allow_declarations
                && k == K::COLON
                && self.at_line_start()
                && self.try_parse_root_declaration()
            {
                // Parsed as a root `BLOCK_FORM` declaration (with optional trailing `ERROR`).
            } else {
                self.parse_entry(close, ctx);
            }
        }
    }

    fn try_parse_root_declaration(&mut self) -> bool {
        if self.is_block_form_at(self.pos) {
            self.parse_block_form();
            true
        } else if self.is_double_colon_sigil_at(self.pos)
            && self.groups_follow(self.pos + 2 + self.name_tokens_at(self.pos + 2))
        {
            self.parse_declaration_with_stray_text();
            true
        } else {
            false
        }
    }

    fn parse_entry(&mut self, close: SyntaxKind, ctx: EntryContext) {
        if let Some(k) = self.map_key_at(self.pos) {
            self.parse_map_entry(close, ctx, k);
        } else if ctx == EntryContext::Scope
            && let Some(head) = self.scope_head_at(self.pos)
        {
            self.parse_scope(head);
        } else if ctx == EntryContext::Paren
            && self.in_value_root
            && let Some(head) = self.scope_head_at(self.pos)
        {
            self.parse_invalid_scope_in_paren(head);
        } else {
            self.builder.start_node(K::SEQ_ITEM.into());
            self.parse_value(close);
            self.builder.finish_node();
        }
    }

    fn parse_map_entry(&mut self, close: SyntaxKind, ctx: EntryContext, k: MapKey) {
        self.builder.start_node(K::MAP_ENTRY.into());
        match k {
            MapKey::String => self.bump_string_literal(),
            MapKey::Name => self.bump_name(),
            MapKey::Simple => self.bump(),
            MapKey::TypeSeat => self.parse_slot(),
        }
        self.bump_while(K::WHITESPACE);
        self.bump(); // ':'

        let mut probe = self.pos;
        while probe < self.tokens.len() && self.tokens[probe].0 == K::WHITESPACE {
            probe += 1;
        }
        if probe < self.tokens.len() && self.tokens[probe].0 == K::NEWLINE {
            let mut next_line_probe = probe + 1;
            let mut has_indent = false;
            if next_line_probe < self.tokens.len()
                && self.tokens[next_line_probe].0 == K::WHITESPACE
            {
                has_indent = true;
                next_line_probe += 1;
            }
            if has_indent && next_line_probe < self.tokens.len() {
                let next_k = self.tokens[next_line_probe].0;
                let starts_nested_entry = self.map_key_at(next_line_probe).is_some()
                    || (ctx == EntryContext::Scope
                        && self.scope_head_at(next_line_probe).is_some());
                if next_k != close && next_k != K::NEWLINE && !starts_nested_entry {
                    self.bump_while(K::WHITESPACE);
                    self.bump(); // newline
                    self.bump_while(K::WHITESPACE); // indentation
                }
            }
        }
        self.parse_value(close);
        self.builder.finish_node();
    }

    fn bump_scope_head(&mut self, head: ScopeHead) {
        match head {
            ScopeHead::String => self.bump_string_literal(),
            ScopeHead::Name => self.bump_name(),
        }
    }

    fn parse_scope(&mut self, head: ScopeHead) {
        self.builder.start_node(K::SCOPE.into());
        self.bump_scope_head(head);
        self.bump_while(K::WHITESPACE);
        self.bump(); // '{'
        self.parse_entries(K::R_BRACE, EntryContext::Scope);
        self.builder.finish_node();
    }

    /// Consumes a `name { ... }` written inside `(...)` as a single `ERROR` node
    /// without parsing a `SCOPE` node inside value arguments.
    fn parse_invalid_scope_in_paren(&mut self, head: ScopeHead) {
        self.builder.start_node(K::ERROR.into());
        self.bump_scope_head(head);
        self.bump_while(K::WHITESPACE);
        self.bump(); // '{'
        let mut depth = 1usize;
        while let Some(k) = self.current_kind() {
            if k == K::QUOTE {
                self.bump_string_literal();
                continue;
            }
            if k == K::L_BRACE {
                depth += 1;
            } else if k == K::R_BRACE {
                depth -= 1;
            }
            self.bump();
            if depth == 0 {
                break;
            }
        }
        self.builder.finish_node();
    }

    /// One value, ending before a `,`, a newline or the enclosing `close`.
    pub(super) fn parse_value(&mut self, close: SyntaxKind) {
        // `key: | prose`: a `|` run as the value. It ends where its markers
        // stop, which is what keeps a `,` or a `}` in the prose from closing
        // the entry.
        self.bump_while(K::WHITESPACE);
        if self.current_kind() == Some(K::PIPE) {
            self.parse_pipe_content();
        }
        let mut is_first = true;
        while let Some(k) = self.current_kind() {
            if k == close || matches!(k, K::COMMA | K::NEWLINE) {
                break;
            }
            match k {
                // `{$ expr }` is an expression; `{` that starts a value is an error.
                K::L_BRACE if self.gate_at(self.pos) => {
                    self.try_parse_inline_form();
                    is_first = false;
                }
                K::L_BRACE if is_first => {
                    self.builder.start_node(K::ERROR.into());
                    self.bump();
                    self.parse_entries(K::R_BRACE, EntryContext::ValueGroup);
                    self.builder.finish_node();
                    is_first = false;
                }
                // `[ ... ]` as a value is blocks, the same `[content]` a
                // form takes, and not a list: read as a list it would close at
                // the first `]`, even one inside `` `code` ``.
                K::L_BRACKET => {
                    self.parse_content_group();
                    is_first = false;
                }
                K::L_PAREN => {
                    self.parse_args_group();
                    is_first = false;
                }
                // An id group: `#(id)`.
                K::HASH if self.id_follows(self.pos) => {
                    self.parse_id_group();
                    is_first = false;
                }
                K::QUOTE => {
                    self.bump_string_literal();
                    is_first = false;
                }
                _ => {
                    if !self.try_parse_inline_form() {
                        if self.name_at(self.pos) {
                            self.bump_name();
                        } else {
                            self.bump();
                        }
                    }
                    is_first = false;
                }
            }
        }
    }
}
