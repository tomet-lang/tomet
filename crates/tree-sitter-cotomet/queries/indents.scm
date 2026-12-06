; Indent hints for cotomet: a `{...}` scope or map, and a `(...)` tuple or a
; `name(...)` call that runs over several lines.

(scope
  "}" @end) @indent

(map
  "}" @end) @indent

(tuple
  ")" @end) @indent

(call
  ")" @end) @indent
