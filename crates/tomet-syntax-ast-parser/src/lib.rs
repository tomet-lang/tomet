//! =[ tomet-ast-parser ]
//!
//! Reference AST parser for Tomet, combining CST parsing ([`tomet_cst_parser`])
//! and AST lowering ([`tomet_lowering`]).
//!
//! =[ Architecture & Responsibilities ]
//!
//! - (Standard Parsing Facade)
//!   -| Provides text-to-AST entry points: [`parse_file`], [`parse_value`], [`parse_data_file`],
//!    | [`parse_cotomet_file`], [`parse_cotomet_value`], [`parse_data_file_or_value`], and
//!    | [`parse_cotomet_file_or_value`].
//!   -| Bridges lossless CST parsing and typed AST representations in a single pass.
//!   -| [`parse_file`], [`parse_value`], and [`parse_data_file`] (as well as their pure cotomet
//!    | counterparts) all lower `name { ... }` scopes and bare dotted keys (`a.b: v`) into nested
//!    | `Tuple`s uniformly across `.tmt` and `.ctmt` (while quoted keys like `"a.b": v` and
//!    | numeric keys like `1.0: v` stay unsplit).
//! - (Nexus Errors)
//!   -| Every entry point refuses a nexus (`@name`, a `::name` declaration, a `::name` connect)
//!    | that has no primary group, `(args)` or `[content]`, with an error at the nexus: `@name`,
//!    | `@name{}`, `@name#(id)`, `@name::rule(a)`, `@name::{a: 1}`, `::name{}`, `::name{}` on an
//!    | owner. A `::` declaration takes no connect. This holds for blocks, inline text, values,
//!    | `-@name` combine items and the `::` header of a data file ([`parse_data_file`]). A bare
//!    | `@name` inside running text is text, and `::{...}` / `::(...)` on an owner that has a
//!    | primary group stay valid. The grammar is in the `tomet-cst-parser` crate docs; the
//!    | refusal is `tomet-lowering`'s.
//! - (Connects)
//!   -| A connect is `::name(...)` / `::{...}`. The single-colon `:name(...)` / `:{...}` is
//!    | refused with the spelling to write instead, for `:` only separates `key: value`.
//!    | `::id(x)` and `::meta(a: 1)` read as the `#(x)` and `{a: 1}` of their owner.

pub use tomet_lowering::{Error, Result};

/// Parse an entire source string as a markup [`tomet_ast::File`]: the CST of
/// the text ([`tomet_cst_parser::parse_cst`]), read as the AST it stands for.
pub fn parse_file(src: &str) -> Result<tomet_ast::File> {
    let cst = tomet_cst_parser::parse_cst(src);
    tomet_lowering::lower_file(&cst).map_err(|e| e.located_in(src))
}

/// Parse an entire source string as one `Value` (a cotomet value/scope
/// document -- no headings, prose, or top-level elements).
///
/// Supports `name { ... }` scopes and bare dotted-key expansion identically
/// to [`parse_file`] and [`parse_data_file`].
pub fn parse_value(src: &str) -> Result<tomet_ast::Value> {
    let root = tomet_cst_parser::parse_cst_value(src);
    tomet_lowering::lower_value(&root).map_err(|e| e.located_in(src))
}

/// Parse an entire source string as a standalone cotomet data file (`.ctmt`),
/// allowing expressions and type seats:
/// optional `::declaration` header at the top, followed by `key: value` entries
/// and `name { ... }` scopes (with unified bare dotted-key expansion).
pub fn parse_data_file(src: &str) -> Result<tomet_ast::File<tomet_ast::Value>> {
    let root = tomet_cst_parser::parse_cst_data_file(src);
    tomet_lowering::lower_data_file(&root, src).map_err(|e| e.located_in(src))
}

/// Parse an entire source string as a pure cotomet data file (`.ctmt`),
/// rejecting expressions, type seats (in value or key position), holes, and block content.
pub fn parse_cotomet_file(src: &str) -> Result<tomet_ast::File<tomet_ast::cotomet::Value>> {
    let root = tomet_cst_parser::parse_cst_data_file(src);
    tomet_lowering::lower_cotomet_file(&root, src).map_err(|e| e.located_in(src))
}

/// Parse an entire source string as a single pure cotomet value.
pub fn parse_cotomet_value(src: &str) -> Result<tomet_ast::cotomet::Value> {
    let root = tomet_cst_parser::parse_cst_value(src);
    tomet_lowering::lower_cotomet_value(&root).map_err(|e| e.located_in(src))
}

/// Parse a cotomet data file or standalone value in a single pass:
/// optional `::declaration` header followed by `key: value` / `name { ... }` entries
/// or a lone value (allowing expressions and type seats in the body).
pub fn parse_data_file_or_value(src: &str) -> Result<tomet_ast::File<tomet_ast::Value>> {
    let root = tomet_cst_parser::parse_cst_data_file(src);
    tomet_lowering::lower_data_file_or_value(&root, src).map_err(|e| e.located_in(src))
}

/// Parse a pure cotomet data file or standalone value in a single pass:
/// optional `::declaration` header followed by `key: value` / `name { ... }` entries
/// or a lone value (rejecting expressions, type seats, holes, and block content).
pub fn parse_cotomet_file_or_value(
    src: &str,
) -> Result<tomet_ast::File<tomet_ast::cotomet::Value>> {
    let root = tomet_cst_parser::parse_cst_data_file(src);
    tomet_lowering::lower_cotomet_file_or_value(&root, src).map_err(|e| e.located_in(src))
}

/// Parse an interpolation starting at `cur`.
pub fn parse_interpolation(cur: &mut tomet_lexer::Cursor) -> Result<tomet_ast::Interpolation> {
    tomet_lowering::interp::parse_interpolation(cur)
}

/// Parse a `$func(args)` or `$(expr)` interpolation directly from a string slice.
pub fn parse_interpolation_str(source: &str) -> Result<tomet_ast::Interpolation> {
    let mut cur = tomet_lexer::Cursor::new(source);
    parse_interpolation(&mut cur).map_err(|e| e.located_in(source))
}

#[cfg(test)]
mod tests;
