; Indent hints for cotomet: a `{...}` scope, and a `(...)` tuple or a
; `name(...)` constructor that runs over several lines.

(scope
  "}" @end) @indent

(tuple
  ")" @end) @indent

(constructor
  ")" @end) @indent
