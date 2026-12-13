//! The entries, scopes and values inside `(...)`, `{...}`, `#(...)` and cotomet roots.

use super::CstParser;
use tomet_cst::SyntaxKind;
use tomet_cst::SyntaxKind as K;

#[derive(Clone, Copy, PartialEq, Eq)]
enum EntryKey {
    String,
    Name,
    Simple,
    /// A key path containing at least one `<$type>` slot (single or dotted),
    /// ending at token index `.0`.
    Path(usize),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ScopeHead {
    String,
    Name,
    /// A scope head path containing at least one `<$type>` slot (single or dotted),
    /// ending at token index `.0`.
    Path(usize),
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

    /// Token index immediately past a key or scope-head path starting at `from`, plus whether
    /// the path contains at least one `<$type>` slot.
    ///
    /// A path is one or more segments separated by tight `.` tokens, where each segment is
    /// either a `<$type(...)>` slot or a name run.
    fn key_path_end(&self, from: usize) -> Option<(usize, bool)> {
        let mut cur = from;
        let mut has_type_slot = false;
        loop {
            if self.raw_kind_at(cur) == Some(K::LT) {
                if let Some((tomet_cst::CstSlotMark::TypeSlot, close)) = self.slot_at(cur) {
                    cur = close + 1;
                    has_type_slot = true;
                } else {
                    return None;
                }
            } else {
                let n = self.name_tokens_at(cur);
                if n > 0 {
                    cur += n;
                } else {
                    return None;
                }
            }
            let prev_end = self.start_of(cur - 1) + self.text_at(cur - 1).len();
            if self.raw_kind_at(cur) == Some(K::DOT)
                && self.start_of(cur) == prev_end
                && self.raw_kind_at(cur + 1).is_some()
                && self.start_of(cur + 1) == prev_end + 1
            {
                cur += 1;
            } else {
                break;
            }
        }
        Some((cur, has_type_slot))
    }

    fn map_key_at(&self, from: usize) -> Option<EntryKey> {
        match self.raw_kind_at(from)? {
            K::QUOTE => {
                let after = self.quoted_end_token(from)?;
                let colon_tok = self.skip_ws_from(after);
                (self.kind_at(colon_tok) == Some(K::COLON)).then_some(EntryKey::String)
            }
            K::INT_NUMBER | K::FLOAT_NUMBER => {
                let colon_tok = self.skip_ws_from(from + 1);
                (self.kind_at(colon_tok) == Some(K::COLON)).then_some(EntryKey::Simple)
            }
            K::TRUE_KW | K::FALSE_KW | K::NONE_KW | K::AUTO_KW => {
                if let Some((end, has_slot)) = self.key_path_end(from)
                    && (has_slot || end > from + 1)
                {
                    let colon_tok = self.skip_ws_from(end);
                    (self.kind_at(colon_tok) == Some(K::COLON)).then_some(if has_slot {
                        EntryKey::Path(end)
                    } else {
                        EntryKey::Name
                    })
                } else {
                    let colon_tok = self.skip_ws_from(from + 1);
                    (self.kind_at(colon_tok) == Some(K::COLON)).then_some(EntryKey::Simple)
                }
            }
            _ => {
                let (end, has_slot) = self.key_path_end(from)?;
                let colon_tok = self.skip_ws_from(end);
                (self.kind_at(colon_tok) == Some(K::COLON)).then_some(if has_slot {
                    EntryKey::Path(end)
                } else {
                    EntryKey::Name
                })
            }
        }
    }

    /// Whether a scope head (`name { ... }`, `<$type> { ... }`, dotted paths such as
    /// `a.<$type> { ... }` / `<$type>.sub { ... }`, or `"..." { ... }`, excluding `{$ ... }`)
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
                let (end, has_slot) = self.key_path_end(from)?;
                let brace = self.skip_ws_from(end);
                (self.kind_at(brace) == Some(K::L_BRACE) && !self.gate_at(brace)).then_some(
                    if has_slot {
                        ScopeHead::Path(end)
                    } else {
                        ScopeHead::Name
                    },
                )
            }
        }
    }

    fn bump_key_path(&mut self, end: usize) {
        while self.pos < end {
            match self.current_kind() {
                Some(K::LT) => self.parse_slot(),
                Some(K::DOT) => self.bump(),
                _ => self.bump_name(),
            }
        }
    }

    pub(super) fn parse_entries(&mut self, close: SyntaxKind) {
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
        self.parse_entries_inside(close);
        self.depth -= 1;
    }

    pub(super) fn parse_data_file_root(&mut self) {
        self.parse_entries_loop(K::ROOT, true);
    }

    pub(super) fn parse_entries_inside(&mut self, close: SyntaxKind) {
        self.parse_entries_loop(close, false);
    }

    fn parse_entries_loop(&mut self, close: SyntaxKind, allow_declarations: bool) {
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
                // Parsed as a root `BLOCK_NEXUS` declaration (with optional trailing `ERROR`).
            } else {
                self.parse_entry(close);
            }
        }
    }

    fn try_parse_root_declaration(&mut self) -> bool {
        if self.is_block_nexus_at(self.pos) {
            self.parse_block_nexus();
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

    fn parse_entry(&mut self, close: SyntaxKind) {
        if let Some(k) = self.map_key_at(self.pos) {
            self.parse_named_entry(close, k);
        } else if let Some(head) = self.scope_head_at(self.pos) {
            self.parse_scope(head);
        } else {
            self.builder.start_node(K::POSITIONAL_ENTRY.into());
            self.parse_value(close);
            self.builder.finish_node();
        }
    }

    fn parse_named_entry(&mut self, close: SyntaxKind, k: EntryKey) {
        self.builder.start_node(K::NAMED_ENTRY.into());
        match k {
            EntryKey::String => self.bump_string_literal(),
            EntryKey::Name => self.bump_name(),
            EntryKey::Simple => self.bump(),
            EntryKey::Path(end) => self.bump_key_path(end),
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
                    || self.scope_head_at(next_line_probe).is_some();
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
            ScopeHead::Path(end) => self.bump_key_path(end),
        }
    }

    fn parse_scope(&mut self, head: ScopeHead) {
        self.builder.start_node(K::SCOPE.into());
        self.bump_scope_head(head);
        self.bump_while(K::WHITESPACE);
        self.bump(); // '{'
        self.parse_entries(K::R_BRACE);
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
                    self.try_parse_expr();
                    is_first = false;
                }
                K::L_BRACE if is_first => {
                    self.builder.start_node(K::ERROR.into());
                    self.bump();
                    self.parse_entries(K::R_BRACE);
                    self.builder.finish_node();
                    is_first = false;
                }
                // `[ ... ]` as a value is blocks, the same `[content]` a
                // nexus takes, and not a list: read as a list it would close at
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
                    if !(self.try_parse_expr() || self.try_parse_inline_nexus()) {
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
