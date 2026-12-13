// External scanner that owns `scalar` tokenization entirely (see
// `grammar.js`'s `scalar` rule). Originally `scalar` was a plain internal
// regex token; that couldn't disambiguate a bare, colon-less,
// identifier-shaped scalar directly inside `(...)`/`{...}` (e.g.
// `@meta(yaml)`'s `yaml`, or `{required}`'s `required`) from `pair`'s
// key token -- both are equal-length matches at that position, and
// tree-sitter's lexer only uses declared precedence to break *equal-length*
// ties, so it always picked `pair`'s key (which then fails to find the
// `:` a key must be followed by) regardless of whether a `:` actually
// followed.
//
// Giving `scalar` an *additional* external alternative next to the old
// internal regex (rather than replacing it) was tried first and rejected:
// with both present, tree-sitter's generated lexer state for that position
// stops being able to prove the internal regex's match is always at least
// as long as `pair`'s key token, so it falls back to always preferring
// the key token there -- reintroducing the same bug for *any* multi-word
// bare scalar (`{hello world}`), not just the identifier-shaped-tie case
// this scanner exists to fix. Replacing the regex outright avoids that: this
// scanner is the *only* way `scalar` ever matches, so there is no competing
// internal alternative left for tree-sitter to under-resolve.
// `LIST_MARKER_TOKEN`/`LIST_MARKER_GAP` (see `grammar.js`'s `list_marker`
// comment) exist for a related but distinct reason: `document.rs::eat_list_marker`
// skips inline whitespace *before* checking for a `(` marker, so
// deciding whether the whitespace right after a list's `-`/`-.` belongs to
// an optional value marker or is just the item's own mandatory content gap
// needs to look *past* that whitespace before committing to either
// reading. Tree-sitter's internal lexer builds one shared DFA across all
// tokens valid at a given parser state and can't backtrack out of it: a
// real space character matches the mandatory-gap token outright and wins
// immediately, before ever getting a chance to look further ahead for a
// bracket. This scanner instead gets one call per position with *all* the
// externals valid there (`valid_symbols`) and picks whichever one actually
// fits after looking as far ahead as it needs to.
//
// Not a byte-for-byte port of `eat_list_marker`: that function operates on
// a *copy* of the cursor and only commits (`cur.set_pos`) on success, so a
// marker that starts looking like `(...)` but turns out not to
// close-and-then-have-trailing-whitespace costs it nothing -- the whole
// line falls back to being reparsed as plain content from the original
// `-`. `TSLexer` has no such rewind (advancing is one-directional even on
// a `false` return), so the same malformed input here just characters
// already stepped over while probing for a closing bracket are lost to
// any other candidate token, typically surfacing as an `ERROR` node
// instead of gracefully degrading to `punctuation`/`text`. Judged an
// acceptable gap for this approximation grammar: well-formed value
// markers (`- (T)`, `- ("?")`, ...) are the real-world case that matters,
// per `docs/cheatsheet.tmt`.
//
// `TYPE_SLOT_OPEN` is the head of a type slot (`<$uuid>`, `<$list(string, length: 6)>`):
// the `<$` and its name. Whether that is a slot at all is not decided by the head --
// `<$x >` and `<$x(a>` are text -- but by what follows it: the `>` right after the name, or
// one `(args)` group and then the `>` right after it. No regex can say that (the group has
// nesting and strings), and a plain token for the head would make `a <$x >` an `ERROR`
// the moment `<$x` was taken, since a token cannot be taken back. So the scanner reads
// ahead past the head, marks the token's end after the name, and emits it only when the slot
// closes; otherwise it declines and the `<` is read as it always was. It is the one token
// that is also tried where a value stands (`key: <$string>`, `@x(<$int>)`): there it must
// win over `scalar`, which would take `<$string>` whole (and `<$uuid` up to its `(`).
#include "tree_sitter/parser.h"

enum TokenType {
  SCALAR,
  LIST_MARKER_TOKEN,
  LIST_MARKER_GAP,
  TYPE_SLOT_OPEN,
};

void *tree_sitter_tomet_external_scanner_create(void) { return NULL; }
void tree_sitter_tomet_external_scanner_destroy(void *payload) { (void)payload; }
unsigned tree_sitter_tomet_external_scanner_serialize(void *payload, char *buffer) {
  (void)payload;
  (void)buffer;
  return 0;
}
void tree_sitter_tomet_external_scanner_deserialize(void *payload, const char *buffer,
                                                          unsigned length) {
  (void)payload;
  (void)buffer;
  (void)length;
}

static bool is_ident_start(int32_t c) {
  return c == '_' || (c >= 'A' && c <= 'Z') || (c >= 'a' && c <= 'z');
}

static bool is_ident_continue(int32_t c) {
  return is_ident_start(c) || (c >= '0' && c <= '9') || c == '.' || c == '-';
}

// The same 9 characters the old regex (`/[^,():\[\]{}\n\r]+/`) excluded.
static bool is_scalar_terminator(int32_t c) {
  switch (c) {
    case ',':
    case '(':
    case ')':
    case ':':
    case '[':
    case ']':
    case '{':
    case '}':
    case '\n':
    case '\r':
      return true;
    default:
      return false;
  }
}

// A type's name segment: an ASCII letter or `_` first, then letters, digits, `_` and `-`.
static bool is_slot_name_continue(int32_t c) {
  return is_ident_start(c) || (c >= '0' && c <= '9') || c == '-';
}

// What `scan_type_slot` found.
enum SlotProbe {
  // A slot: `result_symbol` is set and the token ends after the name.
  SLOT,
  // Not a slot. The lexer stands inside what a scalar would read, so a scalar may go on from
  // there.
  NOT_A_SLOT,
  // Not a slot, and the lexer has gone past where a scalar would stop (the `(` after the
  // name): the token's end is marked after `<$name` and a scalar is that much.
  NOT_A_SLOT_MARKED,
};

// Reads the `(args)` group the lexer stands at, to just after its `)`: `(`/`)` nest, a
// quoted string holds either, and a backslash takes the next character with it -- the same
// closer `tomet-parser` finds for the group. False if it does not close.
static bool skip_args_group(TSLexer *lexer) {
  int depth = 0;
  while (!lexer->eof(lexer)) {
    int32_t c = lexer->lookahead;
    if (c == '\\') {
      lexer->advance(lexer, false);
      if (!lexer->eof(lexer) && lexer->lookahead != '\n') {
        lexer->advance(lexer, false);
      }
      continue;
    }
    if (c == '"' || c == '\'') {
      lexer->advance(lexer, false);
      while (!lexer->eof(lexer) && lexer->lookahead != '\n' && lexer->lookahead != c) {
        if (lexer->lookahead == '\\') {
          lexer->advance(lexer, false);
          if (lexer->eof(lexer) || lexer->lookahead == '\n') {
            break;
          }
        }
        lexer->advance(lexer, false);
      }
      if (lexer->lookahead == c) {
        lexer->advance(lexer, false);
      }
      continue;
    }
    lexer->advance(lexer, false);
    if (c == '(') {
      depth++;
    } else if (c == ')') {
      depth--;
      if (depth == 0) {
        return true;
      }
    }
  }
  return false;
}

// `TYPE_SLOT_OPEN`: the lexer stands at a `<`. See this file's module doc.
static enum SlotProbe scan_type_slot(TSLexer *lexer) {
  lexer->advance(lexer, false); // '<'
  if (lexer->lookahead != '$') {
    return NOT_A_SLOT;
  }
  lexer->advance(lexer, false);
  if (!is_ident_start(lexer->lookahead)) {
    return NOT_A_SLOT;
  }
  while (is_slot_name_continue(lexer->lookahead)) {
    lexer->advance(lexer, false);
  }
  while (lexer->lookahead == '.') {
    lexer->advance(lexer, false);
    if (!is_ident_start(lexer->lookahead)) {
      return NOT_A_SLOT;
    }
    while (is_slot_name_continue(lexer->lookahead)) {
      lexer->advance(lexer, false);
    }
  }
  lexer->mark_end(lexer);
  if (lexer->lookahead == '(') {
    if (!skip_args_group(lexer) || lexer->lookahead != '>') {
      return NOT_A_SLOT_MARKED;
    }
  } else if (lexer->lookahead != '>') {
    return NOT_A_SLOT;
  }
  lexer->result_symbol = TYPE_SLOT_OPEN;
  return SLOT;
}

// Handles both `LIST_MARKER_TOKEN` and `LIST_MARKER_GAP` in one pass --
// see this file's module doc for why they can't be two independent
// lookahead-free tokens.
static bool scan_list_marker_gap(TSLexer *lexer, const bool *valid_symbols) {
  bool want_marker = valid_symbols[LIST_MARKER_TOKEN];
  bool want_gap = valid_symbols[LIST_MARKER_GAP];
  if (!want_marker && !want_gap) {
    return false;
  }

  bool consumed_ws = false;
  while (lexer->lookahead == ' ' || lexer->lookahead == '\t') {
    lexer->advance(lexer, true);
    consumed_ws = true;
  }

  if (want_marker && lexer->lookahead == '(') {
    lexer->advance(lexer, false);
    while (!lexer->eof(lexer) && lexer->lookahead != ')' &&
           lexer->lookahead != '\n' && lexer->lookahead != '\r') {
      lexer->advance(lexer, false);
    }
    if (lexer->lookahead == ')') {
      lexer->advance(lexer, false);
      // A marker only counts as one if followed by whitespace, mirroring
      // `document.rs::eat_list_marker` -- otherwise it's just ordinary
      // line content (e.g. `-(x)text`, no `list_marker` node).
      if (lexer->lookahead == ' ' || lexer->lookahead == '\t') {
        lexer->mark_end(lexer);
        lexer->result_symbol = LIST_MARKER_TOKEN;
        return true;
      }
    }
    // Not a valid marker after all -- see the "not a byte-for-byte
    // port" note above; falling through to the plain-gap check below
    // only helps if no bracket-probing characters were consumed yet,
    // which is no longer the case once execution reaches here.
  }

  if (want_gap && consumed_ws) {
    lexer->mark_end(lexer);
    lexer->result_symbol = LIST_MARKER_GAP;
    return true;
  }

  return false;
}

bool tree_sitter_tomet_external_scanner_scan(void *payload, TSLexer *lexer,
                                                   const bool *valid_symbols) {
  (void)payload;

  if (valid_symbols[LIST_MARKER_TOKEN] || valid_symbols[LIST_MARKER_GAP]) {
    return scan_list_marker_gap(lexer, valid_symbols);
  }

  bool want_slot = valid_symbols[TYPE_SLOT_OPEN];
  if (!valid_symbols[SCALAR] && !want_slot) {
    return false;
  }

  // External scanners run *before* tree-sitter's automatic `extras`
  // skipping (`extras: ($) => [/[ \t]/]` in `grammar.js`), so leading
  // inline whitespace has to be consumed here too -- e.g. `{ id:header1 }`
  // needs this scanner to see past the leading space to notice "id:" is a
  // pair key and decline, not swallow " id" itself as a bogus scalar before
  // ever finding the `:`. `advance(lexer, true)` marks the skipped
  // characters as whitespace/extra, same as the automatic skip would have.
  // Newlines are *not* included: unlike inline whitespace, they're
  // structurally significant (`_blank_gap`), not part of `extras`.
  while (lexer->lookahead == ' ' || lexer->lookahead == '\t') {
    lexer->advance(lexer, true);
  }

  if (want_slot && lexer->lookahead == '<') {
    switch (scan_type_slot(lexer)) {
      case SLOT:
        return true;
      case NOT_A_SLOT_MARKED:
        if (!valid_symbols[SCALAR]) {
          return false;
        }
        lexer->result_symbol = SCALAR;
        return true;
      case NOT_A_SLOT:
        if (!valid_symbols[SCALAR]) {
          return false;
        }
        // A scalar goes on from here, to the next terminator.
        while (!lexer->eof(lexer) && !is_scalar_terminator(lexer->lookahead)) {
          lexer->advance(lexer, false);
        }
        lexer->mark_end(lexer);
        lexer->result_symbol = SCALAR;
        return true;
    }
  }

  if (!valid_symbols[SCALAR]) {
    return false;
  }

  if (lexer->eof(lexer) || is_scalar_terminator(lexer->lookahead)) {
    // The old regex required at least one character (`+`), and never
    // matched starting on a terminator (or `:`, also excluded); an empty
    // match here would let this token fire where it never used to.
    return false;
  }

  // `$(ref)` and `$name(args)` are expressions, not scalars that end at their
  // `(`: left to the grammar's own `expression` rule, which is valid wherever
  // a value is. Without this the `$` or `$name` alone would be taken as the
  // scalar and the `(...)` after it read as a group. (`{$ expr }` starts with
  // the `{`, which is a scalar terminator already.)
  if (lexer->lookahead == '$') {
    lexer->advance(lexer, false);
    if (lexer->lookahead == '(') {
      return false;
    }
  }

  // If this starts with an identifier-shaped run, check what follows it
  // *before* committing to a scalar: a `:` right after means this is
  // actually a `pair` key, not a bare scalar, no matter what the rest
  // of the line looks like -- decline outright so the internal `identifier`
  // token (and `pair`) wins instead, exactly as it already does today
  // whenever the value position is unambiguous (e.g. `key: value`, handled
  // by `_value_scalar`, is untouched by this scanner).
  if (is_ident_start(lexer->lookahead)) {
    int32_t last = 0;
    while (is_ident_continue(lexer->lookahead)) {
      last = lexer->lookahead;
      lexer->advance(lexer, false);
    }
    // `name(` is a constructor, `name:` is a pair key, `name.<$type>` / `name."seg"` is a dotted
    // key/scope path, and `name {` (except `name {$ ... }`) is a scope head: decline so the
    // grammar's internal `identifier` wins instead of `scalar`.
    if (lexer->lookahead == '(' || lexer->lookahead == ':' ||
        (last == '.' && (lexer->lookahead == '<' || lexer->lookahead == '"'))) {
      return false;
    }
    lexer->mark_end(lexer);
    while (lexer->lookahead == ' ' || lexer->lookahead == '\t') {
      lexer->advance(lexer, false);
    }
    if (lexer->lookahead == '{') {
      lexer->advance(lexer, false);
      if (lexer->lookahead != '$') {
        return false;
      }
      lexer->result_symbol = SCALAR;
      return true;
    }
  }

  // A quoted string followed by `:` is a map key too (`"tmtroot/a.tmt": 1`,
  // `tomet-parser`'s `parse_one_entry_with`), and one followed by `{` (other
  // than `{$ ... }`) is a named scope head (`"a/b" { ... }`), so decline the
  // same way and let the internal `string` token win. A quoted string
  // with neither after it stays a scalar, as it always was. `://` is a URI,
  // not a key -- the parser's `is_scheme_uri_colon` -- so it is not declined.
  // The probe stops at a newline: a key or scope head is written on one line.
  if (lexer->lookahead == '"') {
    lexer->advance(lexer, false);
    while (!lexer->eof(lexer) && lexer->lookahead != '"' &&
           lexer->lookahead != '\n' && lexer->lookahead != '\r') {
      if (lexer->lookahead == '\\') {
        lexer->advance(lexer, false);
        if (lexer->eof(lexer)) {
          break;
        }
      }
      lexer->advance(lexer, false);
    }
    if (lexer->lookahead == '"') {
      lexer->advance(lexer, false);
      lexer->mark_end(lexer);
      if (lexer->lookahead == '.') {
        return false;
      }
      while (lexer->lookahead == ' ' || lexer->lookahead == '\t') {
        lexer->advance(lexer, false);
      }
      if (lexer->lookahead == ':') {
        lexer->advance(lexer, false);
        if (lexer->lookahead != '/') {
          return false;
        }
        lexer->advance(lexer, false);
        if (lexer->lookahead != '/') {
          return false;
        }
      }
      if (lexer->lookahead == '{') {
        lexer->advance(lexer, false);
        if (lexer->lookahead != '$') {
          return false;
        }
        lexer->result_symbol = SCALAR;
        return true;
      }
    }
  }

  // Not a `key:` after all (or never looked like one to begin with) --
  // keep consuming exactly like the old regex did: everything up to the
  // next terminator/EOF, so multi-word bare scalars (`{hello world}`) and
  // non-identifier-shaped ones (`{42}`, `{-3.5}`) still produce one whole
  // `scalar` token, not just an identifier-shaped prefix of it.
  while (!lexer->eof(lexer) && !is_scalar_terminator(lexer->lookahead)) {
    lexer->advance(lexer, false);
  }

  lexer->mark_end(lexer);
  lexer->result_symbol = SCALAR;
  return true;
}
