//! =[ tomet-lowering ]
//!
//! Lowering the Tomet Concrete Syntax Tree (CST) into typed AST representations
//! ([`tomet_ast::File`], [`tomet_ast::Value`]).
//!
//! =[ Architecture & Responsibilities ]
//!
//! - (Deterministic Static Lowering Boundary)
//!   -| `tomet-lowering` is strictly a pure, side-effect-free, deterministic lowering engine.
//!    | It performs zero I/O, external file resolution, or dynamic code execution.
//!    | Given an identical CST, it produces identical AST output.
//! - (Nesting Limit)
//!   -| Past [`tomet_cst::MAX_DEPTH`] levels the CST keeps the text flat in a `TOO_DEEP` node,
//!    | and lowering refuses it with an error.
//! - (Named Scopes & Dotted Keys)
//!   -| Named `name { ... }` `SCOPE` nodes are allowed everywhere named `key: value` entries
//!    | can appear: cotomet roots/nested scopes, `(...)` tuples/calls/declarations/element
//!    | args (`ARGS`), and `.tmt` `{ ... }` metadata groups (`META`). Both dotted scope heads
//!    | (`a.b { ... }`) and bare dotted `key: value` entries (`a.b: value`) expand uniformly
//!    | into hierarchical `Tuple`s across `.tmt` and cotomet, while quoted keys (`"a.b"`),
//!    | numeric keys (`1.0`), value keywords (`true`, `false`, `none`, `auto`), and type seats
//!    | stay unsplit. Reopened scopes merge while refusing duplicate leaf bindings
//!    | or value-vs-scope conflicts. [`lower_data_file`] also lowers leading `::name(...)`
//!    | header declarations directly in a single pass from `parse_cst_data_file`.
//! - (Nexus Primary Group)
//!   -| Lowering refuses a nexus (`@name`, a `::name` declaration, a `::name` connect) without a
//!    | primary group, `(args)` or `[content]`, at the nexus, before it reads any group: a
//!    | nameless `::(...)` connect would otherwise merge into the args and pass for them. A `::`
//!    | declaration takes no connect. The grammar is in the `tomet-cst-parser` crate docs.
//! - (Type Seats)
//!   -| A `<$type(args)>` is read from the text between its `<$` and `>` by the expression parser
//!    | the interpolations use, for a type is an expression, and is kept as written: a name or a
//!    | call of one, nothing else. It sits where a hole does (a block, running text, a value), and
//!    | not as an entry of a `{...}` group, which holds `key: value` entries and elements. Which
//!    | names are types, and what their arguments mean, is not asked here.
//! - (Connects)
//!   -| A connect is `::name(...)` or the nameless `::{...}` / `::(...)`. The retired single-colon
//!    | form is kept in the CST as a connect and refused here, with the spelling to write.
//!    | `::id(x)` and `::meta(a: 1)` are the `#(x)` and `{a: 1}` of their owner, written out.

pub mod element;
pub mod error;
pub mod inline;
pub mod interp;
pub mod lower;
pub mod value;

pub use error::{Error, Result};
pub use lower::error_node::lower_error;
pub use lower::{is_declaration, lower_declaration, lower_file};
pub use value::{
    lower_cotomet_file, lower_cotomet_file_or_value, lower_cotomet_value, lower_data_file,
    lower_data_file_or_value, lower_value,
};

#[cfg(test)]
mod tests;
