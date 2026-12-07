; Indent hints for cotomet: a `{...}` scope or meta group, and a `(...)` tuple or a
; `name(...)` constructor that runs over several lines.

(scope
  "}" @end) @indent

(meta_group
  "}" @end) @indent

(tuple
  ")" @end) @indent

(constructor
  ")" @end) @indent
