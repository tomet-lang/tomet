//! Rendering elements, values, args, and connects.

use tomet_ast::{
    Attribute, Block, Connect, ElementView, Expr, ExprKind, Expression, Hole, Placement, Tuple,
    TypeSlot, Value,
};
use tomet_config::PrinterConfig;
use tomet_spelling::{is_name, key_text};
use tomet_style::{ContentLayout, GroupOrder};
use tomet_tree::ValueExt;

use crate::id::render_id;
use crate::inline::{raw_content_text, render_content_blocks};
use crate::value::{render_args, render_meta_declaration, render_nested, render_scope_block};

/// Render an [`Element`] AST node into Tomet syntax:
/// `<sigil><name>(args)[content]{value}`.
pub fn render_element(el: ElementView<'_>, config: &PrinterConfig) -> String {
    {
        if el.name.is_bare_named("hr") && el.data.args.is_none() && el.data.meta.is_none() {
            if let Some(content) = el.content {
                return format!(
                    "---[{}]---{}{}",
                    render_content_blocks(content, config),
                    render_id(el.id),
                    render_connects(el.connects, config)
                );
            } else {
                return format!(
                    "---{}{}",
                    render_id(el.id),
                    render_connects(el.connects, config)
                );
            }
        }
    }

    if el.name.is_bare_named("raw") {
        if el.placement == Placement::Inline
            && el.data.args.is_none()
            && el.data.meta.is_none()
            && el.id.is_none()
            && el.connects.is_empty()
        {
            let body = el.content.and_then(raw_content_text).unwrap_or_default();
            if !body.is_empty() && !body.contains('`') && !body.contains('\n') {
                return format!("`{body}`");
            }
        }

        if el.placement == Placement::Block {
            let lang = el
                .data
                .args
                .as_ref()
                .and_then(|args| {
                    args.get("lang")
                        .or_else(|| args.nth_unnamed(0))
                        .and_then(Value::as_str)
                        .map(String::from)
                })
                .unwrap_or_default();
            let body = el.content.and_then(raw_content_text).unwrap_or_else(|| {
                el.content
                    .map(|content| render_content_blocks(content, config))
                    .unwrap_or_default()
            });
            let fence_style = config
                .format
                .code_fence_lines
                .unwrap_or(tomet_style::FenceLines::Marked);
            let mut out = format!("```{lang}\n");
            if !body.is_empty() {
                for line in body.split('\n') {
                    match fence_style {
                        tomet_style::FenceLines::Marked => {
                            if line.is_empty() {
                                out.push_str("``\n");
                            } else {
                                out.push_str("`` ");
                                out.push_str(line);
                                out.push('\n');
                            }
                        }
                        tomet_style::FenceLines::Bare => {
                            if tomet_spelling::fence_line_requires_marker(line, 3) {
                                out.push_str("`` ");
                                out.push_str(line);
                                out.push('\n');
                            } else {
                                out.push_str(line);
                                out.push('\n');
                            }
                        }
                    }
                }
            }
            out.push_str("```");
            out.push_str(&render_id(el.id));
            out.push_str(&render_connects(el.connects, config));
            return out;
        }
    }

    // A `|` run takes the rest of its lines, so only an element standing on lines of its own can
    // end in one; in running text it keeps its brackets.
    if let Some(layout) = config.format.element_content_style(&el.name.name)
        && (layout != ContentLayout::Pipe || el.placement == Placement::Block)
    {
        let mut out = format!("@{}", el.name.name);
        out.push_str(empty_primary_group(
            el.data.args.is_some(),
            el.content.is_some(),
        ));
        if let Some(args) = &el.data.args {
            out.push('(');
            out.push_str(&render_args(args, Some(&el.name.name), config));
            out.push(')');
        }
        if layout == ContentLayout::Pipe {
            // What follows the content in brackets comes before a run, on the element's line.
            if let Some(value) = &el.data.meta {
                out.push_str(&render_element_value(value, config));
            }
            out.push_str(&render_id(el.id));
            out.push_str(&render_connects(el.connects, config));
            if let Some(content) = el.content {
                let text = render_content_blocks(content, config);
                let lines: Vec<&str> = text.trim_end_matches('\n').lines().collect();
                out.push('\n');
                out.push_str(&layout.render_element(&lines, ""));
            }
            return out;
        }
        if let Some(content) = el.content {
            let text = render_content_blocks(content, config);
            let lines: Vec<&str> = text.lines().collect();
            // `Expanded` keeps its bracket on the element's line, the others open it on the next.
            if layout != ContentLayout::Expanded {
                out.push('\n');
            }
            out.push_str(&layout.render_element(&lines, ""));
        }
        if let Some(value) = &el.data.meta {
            out.push_str(&render_element_value(value, config));
        }
        out.push_str(&render_id(el.id));
        out.push_str(&render_connects(el.connects, config));
        return out;
    }

    // One sigil, whatever the placement. A block-placed element is told apart
    // by standing alone on its line, which is the same condition the parser
    // reads it back with.
    let mut out = format!("@{}", el.name);
    out.push_str(empty_primary_group(
        el.data.args.is_some(),
        el.content.is_some(),
    ));
    let name = el.name.name.as_str();
    out.push_str(&render_groups(
        name,
        el.data.args.as_ref(),
        el.content,
        config,
    ));
    if let Some(meta) = &el.data.meta {
        out.push_str(&render_element_value(meta, config));
    }
    out.push_str(&render_id(el.id));
    out.push_str(&render_connects(el.connects, config));
    out
}

/// Render a [`Hole`] AST node into Tomet syntax:
/// `<?matcher(args){value}>[content]`.
///
/// The head, the matcher and the `(args)` and `{value}` groups, is inside the box and
/// the `[content]` follows its `>`, however `args` and `content` are ordered for an element.
pub fn render_hole(hole: &Hole, config: &PrinterConfig) -> String {
    let mut out = String::from("<?");
    if let Some(matcher) = &hole.matcher {
        out.push_str(&matcher.to_string());
    }
    if let Some(args) = &hole.data.args {
        out.push('(');
        out.push_str(&render_args(args, None, config));
        out.push(')');
    }
    if let Some(value) = &hole.data.meta {
        out.push_str(&render_element_value(value, config));
    }
    out.push('>');
    if let Some(content) = hole.content.as_deref() {
        out.push('[');
        out.push_str(&render_content_blocks(content, config));
        out.push(']');
    }
    out
}

/// Render a [`Attribute`] AST node into Tomet syntax:
/// `::name(args)[content]{value}#(id)`.
pub fn render_declaration(declaration: &Attribute, config: &PrinterConfig) -> String {
    let in_std = matches!(declaration.name.namespace.as_deref(), None | Some("std"));
    if in_std && declaration.name.name == "meta" {
        let mut out = render_meta_declaration(declaration, config);
        out.push_str(&render_id(declaration.id.as_ref()));
        return out;
    }
    let mut out = format!("::{}", declaration.name);
    out.push_str(empty_primary_group(
        declaration.args.is_some(),
        declaration.content.is_some(),
    ));
    out.push_str(&render_groups(
        &declaration.name.name,
        declaration.args.as_ref(),
        declaration.content.as_deref(),
        config,
    ));
    out.push_str(&render_id(declaration.id.as_ref()));
    out
}

/// The `()` a nexus (`@name`, a `::name` declaration or connect) is written with when it has neither `(args)`
/// nor `[content]`: it stands on a primary group, and `{value}`, `#(id)` and a `::connect` only add
/// to one, so without it the head would not read back. Empty, when it already has one.
fn empty_primary_group(has_args: bool, has_content: bool) -> &'static str {
    if has_args || has_content { "" } else { "()" }
}

/// `(args)` and `[content]` as one node of that bare `name` has them, in the order the
/// configuration asks for.
fn render_groups(
    name: &str,
    args: Option<&Tuple>,
    content: Option<&[Block]>,
    config: &PrinterConfig,
) -> String {
    let mut out = String::new();

    let render_args_cb = |out: &mut String| {
        if let Some(args) = args {
            out.push('(');
            out.push_str(&render_args(args, Some(name), config));
            out.push(')');
        }
    };

    let render_content_cb = |out: &mut String| {
        if let Some(content) = content {
            out.push('[');
            out.push_str(&render_content_blocks(content, config));
            out.push(']');
        }
    };

    let order = config
        .element_group_order(name)
        .unwrap_or(GroupOrder::ArgsFirst);
    match order {
        GroupOrder::ArgsFirst => {
            render_args_cb(&mut out);
            render_content_cb(&mut out);
        }
        GroupOrder::ContentFirst => {
            render_content_cb(&mut out);
            render_args_cb(&mut out);
        }
    }

    out
}

/// Renders an element's value: a `{...}` group.
pub(crate) fn render_element_value(value: &tomet_ast::Bindings, config: &PrinterConfig) -> String {
    format!("{{{}}}", render_group_entries(value, config))
}

/// Renders an interpolation in its canonical spelling: `$callee(args)`, `$(ref)` or `{$ expr }`,
/// as the expression calls for ([`tomet_ast::ExprSpelling`]).
///
/// The AST says what an expression is made of; whether a name in it reads back as a name is
/// `tomet-spelling`'s rule, and a tree that was not read from source (the parser only makes
/// names) can hold one that does not. A call whose callee is not read as a name stays in the gate,
/// which reads it as the expression it is.
pub(crate) fn render_interp(interp: &Expression) -> String {
    match &interp.expr.kind {
        ExprKind::Call { callee, .. } if callee_name(callee).is_none_or(|name| !is_name(&name)) => {
            format!("{{$ {} }}", interp.expr)
        }
        _ => interp.to_string(),
    }
}

/// Renders a type seat as the box it is written as, `<$type(args)>`. A seat sits in a block, in
/// running text and in a value, and all three print it so.
pub(crate) fn render_type_seat(seat: &TypeSlot) -> String {
    seat.to_string()
}

/// The dotted name `callee` spells (`macro.gh`), if it is only identifiers joined by `.`.
fn callee_name(callee: &Expr) -> Option<String> {
    match &callee.kind {
        ExprKind::Identifier(name) => Some(name.clone()),
        ExprKind::Member { object, member } => Some(format!("{}.{member}", callee_name(object)?)),
        _ => None,
    }
}

/// Renders the `key: value` / `name { ... }` bindings of a `{...}` group, in source order.
///
/// Entries stay on one line unless a nested scope renders multiline: then every entry gets a
/// line, and nested scopes expand into 2-space indented blocks.
pub(crate) fn render_group_entries(meta: &tomet_ast::Bindings, config: &PrinterConfig) -> String {
    if meta.is_empty() {
        return String::new();
    }
    let multiline = meta.entries().any(|(_, member)| match member {
        tomet_ast::Member::Scope(scope) => {
            crate::value::scope_renders_multiline(scope, config)
        }
        tomet_ast::Member::Value(v) => render_nested(v, config).contains('\n'),
    });
    let rendered: Vec<String> = meta
        .entries()
        .map(|(k, member)| match member {
            tomet_ast::Member::Scope(scope) => {
                if multiline {
                    render_scope_block(k, scope, 1, config)
                } else {
                    crate::value::render_inline_scope(k, scope, config)
                }
            }
            tomet_ast::Member::Value(v) => match k {
                tomet_ast::EntryKey::Name(name) => {
                    format!("{}: {}", key_text(name), render_nested(v, config))
                }
                tomet_ast::EntryKey::TypeSlot(slot) => {
                    format!("{slot}: {}", render_nested(v, config))
                }
            },
        })
        .collect();
    if !multiline {
        format!(" {} ", rendered.join(", "))
    } else {
        let mut out = String::from("\n");
        for line in &rendered {
            out.push_str("  ");
            out.push_str(line);
            out.push('\n');
        }
        out
    }
}

/// Prints each of `connects` as `::name(...)`/`::name[...]`/`::name{...}`,
/// stacked in source order right after whatever comes before it -- a
/// connect takes the same `(args)`/`[content]`/`{value}` groups an
/// element does, introduced by `::` instead of `@`, so this reuses the
/// same group renderers [`render_element`]'s own generic tail does. A
/// connect has no `#(id)` and no connects of its own.
///
/// No leading space or newline: a connect attaches directly to what
/// precedes it, the same tight style `(args)[content]{value}` already
/// print in.
pub(crate) fn render_connects(connects: &[Connect], config: &PrinterConfig) -> String {
    let mut out = String::new();
    for connect in connects {
        out.push_str("::");
        out.push_str(&connect.name.to_string());
        out.push_str(empty_primary_group(
            connect.data.args.is_some(),
            connect.content.is_some(),
        ));
        if let Some(args) = &connect.data.args {
            out.push('(');
            out.push_str(&render_args(args, Some(&connect.name.name), config));
            out.push(')');
        }
        if let Some(content) = &connect.content {
            out.push('[');
            out.push_str(&render_content_blocks(content, config));
            out.push(']');
        }
        if let Some(value) = &connect.data.meta {
            out.push_str(&render_element_value(value, config));
        }
    }
    out
}
