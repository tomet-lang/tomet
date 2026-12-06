// cotomet grammar for tree-sitter -- editor syntax highlighting only.
// An approximation of cotomet syntax, not a match for it;
// see `src/lib.rs` for what it simplifies and `tests/src/cotomet.rs` (in the
// `tomet-tests` package) for how drift from the parser is caught.
//
// A standalone cotomet file (`.ctmt`) is colon-less `name { ... }` scopes and
// `key: value` lines. Entries end at a newline or a `,`; a value is a quoted
// string, a `(...)` tuple, a `name(...)` call (`list(string)` among them), a
// `<$type(...)>` type seat (used in `.blueprint.ctmt` schemas, in both key and
// value positions), or a bare scalar, which may hold spaces (`hello world`) and
// stops at a `,` `)` `}` or a `//` comment. Anonymous `{ ... }` is never a
// value, while named `name { ... }` scopes may appear wherever named entries
// can appear (top level, inside another scope, and inside `(...)` / `{ ... }`
// containers).
//
// A file may open with declarations about itself: `::name`, then `(args)`
// and optionally a `{map}`, on one line (`::kind(catalog, 2)`,
// `::meta(title: "x")`). The `(args)` are required, even when empty
// (`::meta()`). The parser wants them before the first entry; the grammar
// accepts one wherever a top-level entry may stand.
//
// A key and the first word of a bare scalar are the same token (`word`), and
// the token after it says which it was: `:` makes it a key, `(` a callee, `{`
// a scope. That is a one-token decision for the parser, so the grammar needs
// no external scanner. The same goes for a quoted string, which is a key when
// a `:` follows it and a scope name when a `{` follows it.
//
// The words of a scalar are not typed here (`none`, `auto`, `true`, a number): the
// highlight query does that from the node's text.

// A character a word may hold. `:` is left out so a key ends before its
// colon, except in `://` (`https://example.com`), as the parser does.
// `>` is left out so `<$name>` type seats end before their closing `>`.
const WORD_CHAR = String.raw`(?:[^\s,(){}\[\]":>]|:\/\/)`;
// A word does not start with `//` (a comment); a single `/` is fine (`/usr`).
const WORD_START = String.raw`(?:[^\s,(){}\[\]":>\/]|\/[^\s,(){}\[\]":>\/])`;

module.exports = grammar({
  name: "cotomet",

  // A newline ends an entry, so it is not skipped.
  extras: ($) => [/[ \t\r]+/, $.comment],

  rules: {
    source_file: ($) => repeat($._root_item),

    _root_item: ($) => choice($.declaration, $._value_item),

    _value_item: ($) => choice($.scope, $.pair, $._bare_value, ",", $._newline),

    // `name { ... }` / `"a/b" { ... }`: a colon-less namespace scope holding
    // pairs and nested scopes (empty `{}` allowed). Allowed anywhere named
    // entries may appear, while anonymous `{ ... }` is never allowed as a value.
    scope: ($) =>
      seq(
        field(
          "name",
          choice(alias($.word, $.name), alias($.string, $.quoted_name)),
        ),
        "{",
        repeat($._scope_item),
        "}",
      ),

    _scope_item: ($) => choice($.pair, $.scope, ",", $._newline),

    // `::name(args){data}`. The `::` is its own token: where an entry may
    // start it is read as the sigil, and after a key it is two `:` as before.
    // The `(args)` make the declaration (the primary group); the `{data}` after
    // them is optional and only a secondary group, so it cannot stand alone.
    // `prec.right`: a `{` right after a declaration is its data, not the
    // start of the next entry.
    declaration: ($) =>
      prec.right(
        seq(
          "::",
          field("name", alias($.word, $.name)),
          field("arguments", $.arguments),
          optional(field("data", $.map)),
        ),
      ),

    // The `(...)` of a declaration, the `(` right after the name. Its entries
    // are read as a tuple's are: `key: value` pairs and bare values, as in
    // `::meta(title: "x")` and `::kind(catalog, 2)`.
    arguments: ($) => seq(token.immediate("("), repeat($._value_item), ")"),

    _newline: (_) => /\n/,

    comment: (_) => token(seq("//", /[^\n]*/)),

    // `key: value` (or `<$type(...)>: value`). The value may start on the next line.
    pair: ($) =>
      seq(
        field(
          "key",
          choice(
            alias($.word, $.key),
            alias($.string, $.quoted_key),
            $.type_seat,
          ),
        ),
        ":",
        repeat($._newline),
        field("value", $._value),
      ),

    // A value after a `:`: its scalar may
    // hold a `:` of its own (`note: see: this`, as the parser reads it).
    _value: ($) => choice($.string, $.tuple, $.call, $.type_seat, $.scalar),

    // A value where an entry could start instead, in a file or inside a tuple.
    // There the first word and the `:` after it make a key, so a bare
    // scalar holds no `:` of its own.
    _bare_value: ($) =>
      choice(
        $.string,
        $.tuple,
        $.call,
        $.type_seat,
        alias($._bare_scalar, $.scalar),
      ),

    // A type seat (`<$string>`, `<$enum(...)>`, `<$string(optional: true)>`):
    // tight `<$name` head, optional immediate `(args)`, and immediate `>`.
    type_seat: ($) =>
      seq(
        $.type_seat_open,
        optional(seq(token.immediate("("), repeat($._value_item), ")")),
        $.type_seat_close,
      ),

    type_seat_open: (_) =>
      token(
        prec(
          2,
          /<\$[A-Za-z_][A-Za-z0-9_-]*(?:\.[A-Za-z_][A-Za-z0-9_-]*)*/,
        ),
      ),

    type_seat_close: (_) => token.immediate(">"),

    // `(a, b)` / `(k: v)` / `(name { ... })`: a tuple, the one value container of
    // the language. Holds named entries, named scopes, and unnamed entries.
    tuple: ($) => seq("(", repeat($._value_item), ")"),

    map: ($) => seq("{", repeat($._value_item), "}"),

    // `name(arg, ...)`, the `(` right after the name. Arguments may
    // run over several lines and hold named and unnamed entries.
    call: ($) =>
      seq(
        field("function", alias($.word, $.name)),
        token.immediate("("),
        repeat($._value_item),
        ")",
      ),

    // A bare scalar: words on a line, up to a `,` `)` `}` or a comment.
    // A `:` is part of it (`localhost:8080`, `12:30`, `see: this`).
    scalar: ($) =>
      prec.right(
        seq(
          choice($.word, ">"),
          repeat(choice($.word, $._colon_tail, ":", ">")),
        ),
      ),

    _bare_scalar: ($) =>
      prec.right(
        seq(choice($.word, ">"), repeat(choice($.word, $._colon_tail, ">"))),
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
