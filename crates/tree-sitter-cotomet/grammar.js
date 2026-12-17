// cotomet grammar for tree-sitter -- editor syntax highlighting only.
// An approximation of cotomet syntax, not a match for it;
// see `src/lib.rs` for what it simplifies and `tests/src/cotomet.rs` (in the
// `tomet-tests` package) for how drift from the parser is caught.
//
// A standalone cotomet document (`.ctmt`) is colon-less `name { ... }` scopes and
// `key: value` lines. Entries end at a newline or a `,`; a value is a quoted
// string, a `(...)` tuple, a `name(...)` constructor (`list(string)` among them), a
// `<$type(...)>` type slot (used in `.blueprint.ctmt` schemas, in both key and
// value positions), content (`[ ... ]`, or a `|` run: `| prose` continued by `|`
// lines in the same column), or a bare scalar, which may hold spaces (`hello world`) and
// stops at a `,` `)` `}` or a `//` comment. Anonymous `{ ... }` is never a
// value, while named `name { ... }` scopes may appear wherever named entries
// can appear (top level, inside another scope, and inside `(...)` / `{ ... }`
// containers).
//
// A document may open with attributes about itself: `::name`, then `(args)`,
// on one line (`::kind(catalog, 2)`,
// `::meta(title: "x")`). The `(args)` are required, even when empty
// (`::meta()`). The parser wants them before the first entry; the grammar
// accepts one wherever a top-level entry may stand.
//
// A key and the first word of a bare scalar are the same token (`word`), and
// the token after it says which it was: `:` makes it a key, `(` a constructor, `{`
// a scope. That is a one-token decision for the parser, so the grammar needs
// no external scanner. The same goes for a quoted string, which is a key when
// a `:` follows it and a scope name when a `{` follows it.
//
// The words of a scalar are not typed here (`none`, `auto`, `true`, a number): the
// highlight query does that from the node's text.

// A character a word may hold. `:` is left out so a key ends before its
// colon, except in `://` (`https://example.com`), as the parser does.
// `<` and `>` are left out so `<$name>` type slots stay distinct even in
// dotted paths such as `a.<$string>`.
const WORD_CHAR = String.raw`(?:[^\s,(){}\[\]":<>]|:\/\/)`;
// A word does not start with `//` (a comment); a single `/` is fine (`/usr`).
const WORD_START = String.raw`(?:[^\s,(){}\[\]":<>\/]|\/[^\s,(){}\[\]":<>\/])`;

module.exports = grammar({
  name: "cotomet",

  // A newline ends an entry, so it is not skipped.
  extras: ($) => [/[ \t\r]+/, $.comment],

  rules: {
    document: ($) => repeat($._root_item),

    _root_item: ($) => choice($.attribute, $._value_item),

    _value_item: ($) => choice($.scope, $.pair, $._bare_value, ",", $._newline),

    // `name { ... }` / `"a/b" { ... }` / `<$type> { ... }` / `a.<$type> { ... }`:
    // a colon-less namespace scope holding pairs and nested scopes (empty `{}`
    // allowed). Allowed anywhere named entries may appear, while anonymous
    // `{ ... }` is never allowed as a value.
    scope: ($) =>
      seq(
        field(
          "name",
          choice(
            alias($.word, $.name),
            alias($.string, $.quoted_name),
            $.type_slot,
            $.key_path,
          ),
        ),
        "{",
        repeat($._scope_item),
        "}",
      ),

    _scope_item: ($) => choice($.pair, $.scope, ",", $._newline),

    // `::name(args)`. The `::` is its own token: where an entry may start it is
    // read as the sigil, and after a key it is two `:` as before. The `(args)` make
    // the attribute, and are all of it: an attribute takes no `{...}`, which is the
    // sugar of a `::meta(...)` connect.
    attribute: ($) =>
      seq(
        "::",
        field("name", alias($.word, $.name)),
        field("arguments", $.arguments),
      ),

    // The `(...)` of an attribute, the `(` right after the name. Its entries
    // are read as a tuple's are: `key: value` pairs and bare values, as in
    // `::meta(title: "x")` and `::kind(catalog, 2)`.
    arguments: ($) => seq(token.immediate("("), repeat($._value_item), ")"),

    _newline: (_) => /\n/,

    comment: (_) => token(seq("//", /[^\n]*/)),

    // `key: value`, `<$type(...)>: value`, or dotted paths mixing names and type slots.
    // The value may start on the next line.
    pair: ($) =>
      seq(
        field(
          "key",
          choice(
            alias($.word, $.key),
            alias($.string, $.quoted_key),
            $.type_slot,
            $.key_path,
          ),
        ),
        ":",
        repeat($._newline),
        field("value", $._value),
      ),

    // A dotted key or scope-head path mixing names, quoted strings, and `<$type>` slots:
    // `"a"."b"`, `a."b.c".d`, `"a/".<$string>.x`, `<$string>.enable`, `a.<$string>`.
    key_path: ($) =>
      choice(
        seq(
          choice($.type_slot, alias($.string, $.quoted_key)),
          repeat1(
            seq(
              alias($._dot_tail, $.key),
              optional(choice($.type_slot, alias($.string, $.quoted_key))),
            ),
          ),
        ),
        seq(
          alias($.word, $.key),
          choice($.type_slot, alias($.string, $.quoted_key)),
          repeat(
            seq(
              alias($._dot_tail, $.key),
              optional(choice($.type_slot, alias($.string, $.quoted_key))),
            ),
          ),
        ),
      ),

    _dot_tail: (_) => token.immediate(new RegExp(`\\.${WORD_CHAR}*`)),

    // A value after a `:`: its scalar may
    // hold a `:` of its own (`note: see: this`, as the parser reads it).
    _value: ($) =>
      choice(
        $.string,
        $.tuple,
        $.constructor,
        $.type_slot,
        $.content,
        $.pipe_run,
        $.scalar,
      ),

    // A value where an entry could start instead, in a document or inside a tuple.
    // There the first word and the `:` after it make a key, so a bare
    // scalar holds no `:` of its own.
    _bare_value: ($) =>
      choice(
        $.string,
        $.tuple,
        $.constructor,
        $.type_slot,
        $.content,
        $.pipe_run,
        alias($._bare_scalar, $.scalar),
      ),

    // A type slot (`<$string>`, `<$enum(...)>`, `<$string(optional: true)>`):
    // tight `<$name` head, optional immediate `(args)`, and immediate `>`.
    type_slot: ($) =>
      seq(
        $.type_slot_open,
        optional(seq(token.immediate("("), repeat($._value_item), ")")),
        $.type_slot_close,
      ),

    type_slot_open: (_) =>
      token(
        prec(2, /<\$[A-Za-z_][A-Za-z0-9_-]*(?:\.[A-Za-z_][A-Za-z0-9_-]*)*/),
      ),

    type_slot_close: (_) => token.immediate(">"),

    // Content, `[ ... ]`: Tomet prose held as a value. Its inside is Tomet, which
    // this grammar does not read: the brackets nest, and what is between them is text.
    content: ($) => seq("[", repeat(choice($.content_text, $.content)), "]"),

    content_text: (_) => token(/[^\[\]]+/),

    // Content as a `|` run: a `|` and the rest of its line, then every following
    // line that opens with a `|` (the parser wants it in the first one's column).
    // Each later line is one token with the newline before it, so the run goes on
    // exactly where a `|` follows and a newline ends the entry everywhere else.
    pipe_run: ($) => seq($._pipe_first, repeat($._pipe_more)),

    _pipe_first: (_) => token(seq("|", /[^\n]*/)),

    _pipe_more: (_) => token(seq("\n", /[ \t]*/, "|", /[^\n]*/)),

    // `(a, b)` / `(k: v)` / `(name { ... })`: a tuple, the one value container of
    // the language. Holds named entries, named scopes, and unnamed entries.
    tuple: ($) => seq("(", repeat($._value_item), ")"),

    // `name(arg, ...)`, the `(` right after the name. Arguments may
    // run over several lines and hold named and unnamed entries.
    constructor: ($) =>
      seq(
        field("name", alias($.word, $.name)),
        token.immediate("("),
        repeat($._value_item),
        ")",
      ),

    // A bare scalar: words on a line, up to a `,` `)` `}` or a comment.
    // A `:` is part of it (`localhost:8080`, `12:30`, `see: this`).
    scalar: ($) =>
      prec.right(
        seq(
          choice($.word, "<", ">"),
          repeat(choice($.word, $._colon_tail, ":", "<", ">")),
        ),
      ),

    _bare_scalar: ($) =>
      prec.right(
        seq(
          choice($.word, "<", ">"),
          repeat(choice($.word, $._colon_tail, "<", ">")),
        ),
      ),

    _colon_tail: (_) => token(new RegExp(`:${WORD_CHAR}+`)),

    word: (_) => token(new RegExp(`${WORD_START}${WORD_CHAR}*`)),

    string: ($) =>
      seq(
        '"',
        repeat(choice(token.immediate(prec(1, /[^"\\]+/)), $.escape_sequence)),
        '"',
      ),

    escape_sequence: (_) => token.immediate(seq("\\", /[\s\S]/)),
  },
});
