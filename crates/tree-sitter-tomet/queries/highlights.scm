; Syntax highlighting for Tomet, using the standard capture names
; shared across tree-sitter-based editors (Zed, Neovim, Helix, ...).
; Loaded by `apps/zed-extension` via a symlink at
; `apps/zed-extension/languages/tomet/highlights.scm`.
;
; Zed's themes don't key off the `@markup.*` names at all -- Zed has its
; own fixed capture vocabulary (`@title`, `@emphasis`, `@emphasis.strong`,
; `@text.literal`, ...; see `zed.dev/docs/extensions/languages`), and an
; unmatched capture just renders uncolored rather than falling back to
; anything. Zed resolves multiple captures on one node right-to-left (first
; capture it has theme styling for, tried from the right), so the Zed name
; is appended after the standard one below rather than replacing it -- this
; keeps the query working for both Zed and standard-capture editors.

; The `[`/`]` wrapping a heading's content have no node of their own in
; the grammar (unlike `args_group`/`content_group`/`value_group`'s
; delimiters below), so without an explicit capture here they'd just
; inherit `heading`'s own `@title` below -- same color as the content,
; not as `heading_marker`. Capturing them to match `heading_marker`
; instead keeps "structural" (`=`/`[`/`]`) and "content" visually
; distinct, without touching the content's own color.
(section_marker) @markup.heading.marker @punctuation.special
(section "[" @punctuation.special)
(section "]" @punctuation.special)
(section) @markup.heading @title

(thematic_break) @punctuation.special

; Two backticks at the start of a line: the whole line is raw.
(line_raw) @markup.raw.block @text.literal

; A `;` at the start of a line breaks the block.
(semi_break) @punctuation.special

; A `\` followed by an ASCII punctuation run escapes it as plain text.
(escape) @string.escape @punctuation.special

; Same reasoning as the heading brackets above: `titled_thematic_break`'s
; `[`/`]` have no node of their own, so without an explicit capture they'd
; just inherit the whole node's `@title` below.
(thematic_break_marker) @punctuation.special
(titled_thematic_break "[" @punctuation.special)
(titled_thematic_break "]" @punctuation.special)
(titled_thematic_break) @markup.heading @title

; `@comment` is shared vocabulary between the standard capture set and
; Zed's own (unlike `@markup.*` above), so one capture covers both.
(line_comment) @comment
(block_comment) @comment

(emphasis) @markup.italic @emphasis
(strong) @markup.bold @emphasis.strong

(code_span) @markup.raw.inline @text.literal

; ``` fence sugar for `<codeblock>(lang:xxx)[code]` -- same raw/literal
; treatment as `code_span` above, plus its own marker color so the
; ``` delimiters read as structural, not as part of the code.
(fenced_code_block) @markup.raw.block @text.literal
(fence_marker) @punctuation.special
(line_marker) @punctuation.special

(unordered_list_item) @markup.list.unnumbered @keyword.control
(ordered_list_item) @markup.list.numbered @keyword.control

; Outliner status markers (`- (T)`, `- (?)`, `- ("in progress")`) -- a
; distinct color from the rest of the item's content, same idea as
; `heading_marker` above.
(list_marker) @markup.list.marker @constant

; The `@name` element sigil and its name. There is one element sigil
; whatever the element's placement -- see `grammar.js`.
(inline_element "@" @tag)
(inline_element name: (identifier) @tag)

; A `::name` declaration about the document: the same colours as an element,
; since it is one -- its sigil says where it belongs, not what it looks like.
(document_element "::" @tag)
(document_element name: (identifier) @tag)

; `{$ ... }` / `$(...)` / `$call(...)` interpolation
(interpolation "{$" @punctuation.special)
(interpolation "$(" @punctuation.special)
(interpolation "}" @punctuation.special)
(interpolation ")" @punctuation.special)
(interp_dollar_head) @function
(interp_dollar_call ")" @function)
(interp_call name: (identifier) @function)
(interp_call member: (identifier) @function)
(interp_call "(" @function)
(interp_call ")" @function)

; Call syntax in values (`list(string)`, `enum(...)`): callee and delimiters share @function
(call name: (identifier) @function)
(call "(" @function)
(call ")" @function)

(number) @number

; `(args)`/`[content]`/`{value}` group delimiters.
(args_group "(" @punctuation.bracket)
(args_group ")" @punctuation.bracket)
(tuple "(" @punctuation.bracket)
(tuple ")" @punctuation.bracket)
(content_group "[" @punctuation.bracket)
(content_group "]" @punctuation.bracket)
(content_group) @variable.parameter @variable.other
(marked_content "|" @punctuation.special @keyword.control)
(value_group "{" @punctuation.bracket)
(value_group "}" @punctuation.bracket)

; Element framing: element delimiters share @tag with the sigil and name,
; keeping the element shell visually unified while content/args keep their own colors.
(inline_element (args_group "(" @tag))
(inline_element (args_group ")" @tag))
(inline_element (content_group "[" @tag))
(inline_element (content_group "]" @tag))
(inline_element (value_group "{" @tag))
(inline_element (value_group "}" @tag))
(document_element (args_group "(" @tag))
(document_element (args_group ")" @tag))
(document_element (content_group "[" @tag))
(document_element (content_group "]" @tag))
(document_element (value_group "{" @tag))
(document_element (value_group "}" @tag))

; Connect framing: named connects (::rule()) use subdued punctuation gray
(connect "::" @punctuation.special)
(connect name: (identifier) @punctuation.special)
(connect (args_group "(" @punctuation.special))
(connect (args_group ")" @punctuation.special))
(connect (content_group "[" @punctuation.special))
(connect (content_group "]" @punctuation.special))
(connect (value_group "{" @punctuation.special))
(connect (value_group "}" @punctuation.special))

; Id framing: #(foobar) on an element or a connect -- same subdued
; punctuation color as a connect, not @tag, since it's a slot, not a
; second sigil.
(id_group "#" @punctuation.special)
(id_group "(" @punctuation.special)
(id_group ")" @punctuation.special)

; `<...>` boxes. A name tag (`<PATH>`) is a label for the reader that tomet gives no
; meaning. A hole (`<?int(n)>[...]`) is drawn by its head and its closing `>`, so the
; whole box reads as one range; the groups inside keep the colours of any group.
(label) @string.special
(hole_open) @keyword.operator @keyword
(hole_close) @keyword.operator @keyword

; A type seat (`<$uuid(default: auto)>`) is a place for a value of that type, so it is
; drawn as a type: the `<$` with the type's name, and the closing `>`. The arguments
; between them keep the colours of an expression.
(type_seat_open) @type
(type_seat_close) @type
(type_seat "(" @punctuation.bracket)
(type_seat ")" @punctuation.bracket)

; Bare double colons on inline elements and sections (::(), ::{}) use distinct keyword color.
; A declaration's own `::` is its sigil, coloured as a tag above, and it takes no connect.
(inline_element "::" @keyword.control)
(section "::" @keyword.control)

; well-known `@(url:..)`/`@(file:..)`/`@(ref:..)` link-shaped elements
; render as links even though the grammar doesn't special-case them
; structurally (that inference is `tomet-html`'s job, not the
; grammar's) -- highlighting the `map_entry` key is close enough here.
(map_entry key: (identifier) @property)
(map_entry key: (string) @property)
(scope name: (identifier) @type)
(scope name: (string) @type)
(scope "{" @punctuation.bracket)
(scope "}" @punctuation.bracket)

(string) @string
(scalar) @string.special

(punctuation) @punctuation.delimiter

; Expressions: operators, lambdas, `doc#id`, `addr(...)`, named arguments
(interp_binary ["||" "&&" "==" "!=" "<=" ">=" "<" ">" "+" "-"] @punctuation.special)
(interp_lambda "=>" @punctuation.special)
(interp_lambda params: (identifier) @variable.parameter)
(interp_hash "#" @punctuation.special)
(interp_addr) @string.special
(interp_named_arg name: (identifier) @property)
(interp_member member: (identifier) @function)
(interp_group "(" @punctuation.bracket)
(interp_group ")" @punctuation.bracket)
(interp_group "," @punctuation.delimiter)
