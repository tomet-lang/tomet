//! =[ cotomet-edit ]
//!
//! Comment- and format-preserving CST editor for standalone cotomet (`.ctmt`)
//! data documents.
//!
//! [`Document`] parses `.ctmt` source text into a lossless CST
//! ([`tomet_cst_parser::parse_cst_data_file`]) validated by the pure cotomet
//! AST parser ([`tomet_ast_parser::parse_cotomet_document`]), and performs targeted
//! in-place edits that preserve leading `::declaration` headers, comments, blank
//! lines, indentation, and formatting of untouched entries byte-for-byte.
//!
//! =[ Editing Semantics ]
//!
//! - **Logical path resolution**: Unified with cotomet's bare dotted-key
//!   expansion so `a.b: 1`, `a { b: 1 }`, `a.b { c: 1 }`, and inline `a: (b: 1)`
//!   all resolve along the same logical key path. Quoted keys (`"a.b"`) and
//!   numeric keys (`1.0`) remain single-segment literal keys.
//! - **Updating existing keys ([`Document::set`])**: Updates only the value
//!   expression span on `NAMED_ENTRY` targets (keeping key spelling, whitespace,
//!   and trailing inline `// comments`), and updates `SCOPE` blocks cleanly via
//!   [`cotomet_print::print_scope_block`] or `<key>: <inline_value>`.
//! - **Adding new keys ([`Document::set`])**: Inserts inside the deepest
//!   matching parent `SCOPE` (or inline `ARGS` tuple), after matching sibling
//!   dotted entries when all segments are bare identifiers (falling back to
//!   nested `SCOPE` syntax otherwise), or appends at EOF via `cotomet-print`.
//! - **Removing keys ([`Document::remove`])**: Removes matching entries cleanly
//!   without eating surrounding comments or blank lines, and recursively prunes
//!   parent `SCOPE`s left empty without interior comments.
//! - **Structural diffing ([`Document::apply_value`])**: Recursively diffs named
//!   maps against a target [`Value`], preserving untouched formatting and
//!   comments while synchronizing the document's value.

use std::fmt;

use tomet_ast::cotomet::{Bindings, Member, Scope, Tuple, Value};

mod cst;
mod edit;

#[cfg(test)]
mod tests;

/// Errors returned when parsing or editing a cotomet [`Document`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EditError {
    /// The source text failed to parse as a valid pure cotomet data file.
    Syntax(tomet_ast_parser::Error),
    /// An empty key path (`&[]`) was passed to [`Document::set`] or [`Document::remove`].
    EmptyPath,
    /// A strict prefix of the target path is bound to a non-map value (scalar,
    /// call, element, or unnamed/mixed tuple), or an invalid empty key segment was given.
    Conflict {
        /// Key path to the conflicting binding.
        path: Vec<String>,
        /// Human-readable description of the conflict.
        message: String,
    },
    /// [`Document::apply_value`] received a root value that is not a named map [`Value::Tuple`].
    NonMapRoot,
}

impl From<tomet_ast_parser::Error> for EditError {
    fn from(err: tomet_ast_parser::Error) -> Self {
        Self::Syntax(err)
    }
}

impl fmt::Display for EditError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Syntax(err) => err.fmt(f),
            Self::EmptyPath => f.write_str("key path must not be empty"),
            Self::Conflict { path, message } => {
                if path.is_empty() {
                    f.write_str(message)
                } else {
                    write!(f, "conflict at `{}`: {message}", path.join("."))
                }
            }
            Self::NonMapRoot => f.write_str("root value must be a named map tuple"),
        }
    }
}

impl std::error::Error for EditError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Syntax(err) => Some(err),
            _ => None,
        }
    }
}

/// An editable pure cotomet (`.ctmt`) document backed by its source text and
/// validated AST body.
///
/// Unedited portions of the source — leading `::declaration` headers, comments,
/// blank lines, alignment, and key spellings — are preserved 100% byte-identically.
#[derive(Debug, Clone, PartialEq)]
pub struct Document {
    src: String,
    body: Scope,
}

impl Document {
    /// Parses and validates `src` as a pure cotomet data file.
    ///
    /// Preserves the input source text byte-identically (`Document::parse(src)?.as_str() == src`).
    pub fn parse(src: &str) -> Result<Self, EditError> {
        let file = tomet_ast_parser::parse_cotomet_document(src)?;
        Ok(Self {
            src: src.to_string(),
            body: file.body,
        })
    }

    /// Returns the document's current source text.
    pub fn as_str(&self) -> &str {
        &self.src
    }

    /// Returns the document body as a pure cotomet [`Scope`].
    pub fn to_scope(&self) -> Scope {
        self.body.clone()
    }

    /// Returns the document body projected as a pure cotomet [`Value::Tuple`].
    pub fn to_value(&self) -> Value {
        scope_to_tuple_value(&self.body)
    }

    /// Looks up the value bound at logical `path`, unifying dotted keys, scopes,
    /// and inline all-named tuples.
    ///
    /// Returns `Some(self.to_value())` when `path` is empty, and `None` when any
    /// segment is absent or descends into a non-map value.
    pub fn get(&self, path: &[&str]) -> Option<Value> {
        if path.is_empty() {
            return Some(self.to_value());
        }
        let mut cur_bindings: &Bindings = self.body.bindings();
        for (i, &segment) in path.iter().enumerate() {
            let member = cur_bindings.get(segment)?;
            if i + 1 == path.len() {
                return Some(match member {
                    Member::Value(v) => v.clone(),
                    Member::Scope(s) => scope_to_tuple_value(s),
                });
            }
            cur_bindings = match member {
                Member::Scope(s) => s.bindings(),
                Member::Value(Value::Tuple(t)) if t.has_no_items() => t.bindings(),
                _ => return None,
            };
        }
        None
    }

    /// Sets `path` to `value` in place, preserving surrounding comments, formatting,
    /// and existing style (dotted keys, scopes, or inline `ARGS` tuples).
    ///
    /// Returns [`EditError::EmptyPath`] if `path` is empty, or [`EditError::Conflict`]
    /// if any strict prefix of `path` is bound to a non-map value.
    pub fn set(&mut self, path: &[&str], value: Value) -> Result<(), EditError> {
        let next_src = edit::set_value(&self.src, &self.body, path, &value)?;
        let file = tomet_ast_parser::parse_cotomet_document(&next_src)?;
        self.src = next_src;
        self.body = file.body;
        Ok(())
    }

    /// Removes `path` (and all entries beneath `path` if it denotes a prefix) from
    /// the document.
    ///
    /// Returns `Ok(false)` if `path` does not exist, `Ok(true)` if removed, or
    /// [`EditError::EmptyPath`] if `path` is empty. Parent `SCOPE` blocks left with
    /// zero entries and zero interior comments are pruned recursively.
    pub fn remove(&mut self, path: &[&str]) -> Result<bool, EditError> {
        let Some(next_src) = edit::remove_key(&self.src, path)? else {
            return Ok(false);
        };
        let file = tomet_ast_parser::parse_cotomet_document(&next_src)?;
        self.src = next_src;
        self.body = file.body;
        Ok(true)
    }

    /// Recursively diffs `self.to_value()` against `target` on named maps, removing
    /// deleted keys, updating changed leaves, and inserting added keys while preserving
    /// comments and formatting on untouched entries.
    ///
    /// Returns [`EditError::NonMapRoot`] if `target` is not an all-named [`Value::Tuple`].
    pub fn apply_value(&mut self, target: &Value) -> Result<(), EditError> {
        let mut staged_src = self.src.clone();
        let mut staged_body = self.body.clone();
        edit::apply_target_value(&mut staged_src, &mut staged_body, target)?;
        self.src = staged_src;
        self.body = staged_body;
        Ok(())
    }
}

impl fmt::Display for Document {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.src)
    }
}

fn scope_to_tuple_value(scope: &Scope) -> Value {
    let pairs = scope.entries().map(|(k, m)| {
        let val = match m {
            Member::Value(v) => v.clone(),
            Member::Scope(s) => scope_to_tuple_value(s),
        };
        (k.clone(), val)
    });
    Value::Tuple(Tuple::from_named(pairs))
}
