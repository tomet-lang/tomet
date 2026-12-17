; Syntax highlighting for cotomet (`.ctmt`), using the standard capture names
; shared across tree-sitter-based editors (Zed, Neovim, Helix, ...).
;
; A bare scalar is typed from its text, as the parser types it: `none`,
; `auto`, `true`, `false` and a JSON number are not strings. The three patterns for
; `(scalar)` exclude one another, so it does not matter which an editor
; applies first.

(comment) @comment

(string) @string
(escape_sequence) @string.escape

; content, `[ ... ]` or a `|` run: Tomet prose held as a value
(content_text) @string
(pipe_run) @string

; the key of a `key: value` entry
(key) @property
(quoted_key) @property

(pair
  ":" @punctuation.delimiter)
"," @punctuation.delimiter

[
  "{"
  "}"
  "("
  ")"
  "["
  "]"
] @punctuation.bracket

; `name { ... }` / `"a/b" { ... }`, a colon-less namespace scope
(scope
  name: (name) @type)
(scope
  name: (quoted_name) @type)

; `<$type>` / `<$type(args)>` type slots in `.blueprint.ctmt` schemas
(type_slot_open) @type
(type_slot_close) @type

; `::name(args)`, an attribute about the document: coloured like an element
; in a document, since the tomet grammar does the same for `::name`.
(attribute "::" @tag)
(attribute name: (name) @tag)

; `string(...)`, `int(...)`, `float(...)` are resolved by the parser; any
; other constructor (`list(string)`, a type, among them) is left for a later pass.
(constructor
  name: (name) @function.builtin
  (#match? @function.builtin "^(string|int|float)$"))
(constructor
  name: (name) @function
  (#not-match? @function "^(string|int|float)$"))

((scalar) @constant.builtin
  (#match? @constant.builtin "^(none|auto|true|false)$"))

((scalar) @number
  (#match? @number "^-?(0|[1-9][0-9]*)(\\.[0-9]+)?([eE][+-]?[0-9]+)?$"))

((scalar) @string
  (#not-match? @string "^(none|auto|true|false|-?(0|[1-9][0-9]*)(\\.[0-9]+)?([eE][+-]?[0-9]+)?)$"))
