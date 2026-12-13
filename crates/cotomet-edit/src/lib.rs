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
//! - **Strict `Scope` vs `Value` preservation**: [`Member::Scope`] always renders
//!   as an open `name { ... }` / `name {}` scope block, and [`Member::Value`] always
//!   renders as `key: <value>` (even when the value is an all-named [`Value::Tuple`]).
//! - **Logical path resolution**: Unified with cotomet's bare dotted-key
//!   expansion so `a.b: 1`, `a { b: 1 }`, `a.b { c: 1 }`, and inline `a: (b: 1)`
//!   all resolve along the same logical key path. Quoted keys (`"a.b"`) and
//!   numeric keys (`1.0`) remain single-segment literal keys.
//! - **Updating existing keys ([`Document::set`])**: Updates only the value
//!   expression span on `NAMED_ENTRY` targets when setting a [`Member::Value`]
//!   (keeping key spelling, whitespace, and trailing inline `// comments`), and
//!   converts cleanly in place between `SCOPE` (`name { ... }`) and `NAMED_ENTRY`
//!   (`key: <value>`) when changing member kind.
//! - **Adding new keys ([`Document::set`])**: Inserts inside the deepest
//!   matching parent `SCOPE` (or inline `ARGS` tuple), after matching sibling
//!   dotted entries when all segments are bare identifiers (falling back to
//!   nested `SCOPE` syntax otherwise), or appends at EOF via `cotomet-print`.
//! - **Removing keys ([`Document::remove`])**: Removes matching entries cleanly
//!   without eating surrounding comments or blank lines, and recursively prunes
//!   parent `SCOPE`s left empty without interior comments.
//! - **Structural diffing ([`Document::apply_scope`])**: Recursively diffs
//!   [`Document::body`] against a target [`Scope`] strictly by [`Member`] kind and
//!   value, preserving untouched formatting and comments.
//! - **Header declaration editing**: Inspects and edits `::name(...)` header
//!   declarations via [`Document::attribute`], [`Document::get_attribute_arg`],
//!   [`Document::set_attribute_arg`], [`Document::remove_attribute_arg`], and
//!   [`Document::remove_attribute`].

use std::fmt;

use tomet_ast::Attribute;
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
    /// An empty key path (`&[]`) was passed to an editing method.
    EmptyPath,
    /// A strict prefix of the target path is bound to a non-container value
    /// (scalar, constructor, element, or unnamed/mixed tuple), or an invalid
    /// empty key segment or attribute name was given.
    Conflict {
        /// Key path to the conflicting binding.
        path: Vec<String>,
        /// Human-readable description of the conflict.
        message: String,
    },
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

/// An editable pure cotomet (`.ctmt`) document backed by its source text,
/// parsed header declarations, and validated AST body.
///
/// Unedited portions of the source — leading `::declaration` headers, comments,
/// blank lines, alignment, and key spellings — are preserved 100% byte-identically.
#[derive(Debug, Clone, PartialEq)]
pub struct Document {
    src: String,
    header: Vec<Attribute>,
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
            header: file.header,
            body: file.body,
        })
    }

    /// Returns the document's current source text.
    pub fn as_str(&self) -> &str {
        &self.src
    }

    /// Returns the document's leading `::name(...)` header declarations.
    pub fn header(&self) -> &[Attribute] {
        &self.header
    }

    /// Returns the document body as a pure cotomet [`Scope`].
    pub fn body(&self) -> &Scope {
        &self.body
    }

    /// Looks up the exact [`Member`] bound at logical `path`, descending through
    /// [`Scope`] bindings and keyed-only [`Value::Tuple`] bindings without
    /// collapsing scopes into tuples.
    ///
    /// Returns `None` when `path` is empty, any segment is absent, or a strict
    /// prefix resolves to a non-container value.
    pub fn get(&self, path: &[&str]) -> Option<&Member> {
        lookup_member(self.body.bindings(), path)
    }

    /// Sets `path` to `member` in place, preserving surrounding comments,
    /// formatting, and existing style while strictly preserving [`Member::Scope`]
    /// (`name { ... }` / `name {}`) vs [`Member::Value`] (`key: <value>`).
    ///
    /// Returns [`EditError::EmptyPath`] if `path` is empty, or [`EditError::Conflict`]
    /// if any strict prefix of `path` is bound to a non-container value.
    pub fn set(&mut self, path: &[&str], member: Member) -> Result<(), EditError> {
        let next_src = edit::set_member(&self.src, &self.body, path, &member)?;
        self.commit(next_src)
    }

    /// Removes `path` (and all entries beneath `path` if it denotes a prefix) from
    /// the document body.
    ///
    /// Returns `Ok(false)` if `path` does not exist, `Ok(true)` if removed, or
    /// [`EditError::EmptyPath`] if `path` is empty. Parent `SCOPE` blocks left with
    /// zero entries and zero interior comments are pruned recursively.
    pub fn remove(&mut self, path: &[&str]) -> Result<bool, EditError> {
        let Some(next_src) = edit::remove_key(&self.src, path)? else {
            return Ok(false);
        };
        self.commit(next_src)?;
        Ok(true)
    }

    /// Recursively diffs [`Self::body`] against `target`, strictly distinguishing
    /// [`Member::Scope`] from [`Member::Value`], removing deleted keys, updating
    /// changed leaves, and inserting added keys while preserving comments and
    /// formatting on untouched entries.
    pub fn apply_scope(&mut self, target: &Scope) -> Result<(), EditError> {
        let mut staged_src = self.src.clone();
        let mut staged_body = self.body.clone();
        edit::apply_target_scope(&mut staged_src, &mut staged_body, target)?;
        self.commit(staged_src)
    }

    /// Returns the first header `::name(...)` declaration matching written attribute
    /// `name` (e.g. `"upstream"` or `"ns.attr"`).
    pub fn attribute(&self, name: &str) -> Option<&Attribute> {
        self.header
            .iter()
            .find(|attr| attribute_name_matches(&attr.name, name))
    }

    /// Looks up the [`Member`] at logical `path` inside the matching `::attr(...)`
    /// header declaration's argument bindings, descending through [`Scope`] and
    /// keyed-only [`Value::Tuple`] bindings.
    ///
    /// Returns `None` if `path` is empty, no matching attribute exists, or any
    /// segment is absent.
    pub fn get_attribute_arg(&self, attr: &str, path: &[&str]) -> Option<Member> {
        let attribute = self.attribute(attr)?;
        let args = attribute.args.as_ref()?;
        let pure_args = Tuple::try_from(args.clone()).ok()?;
        lookup_member(pure_args.bindings(), path).cloned()
    }

    /// Sets `path` to `member` inside the matching `::attr(...)` header declaration.
    ///
    /// If no matching `::attr(...)` declaration exists, inserts a new one cleanly
    /// in the header region (after existing `::...` declarations, or at the top
    /// before the body while preserving leading file comments).
    pub fn set_attribute_arg(
        &mut self,
        attr: &str,
        path: &[&str],
        member: Member,
    ) -> Result<(), EditError> {
        let existing_args = self
            .attribute(attr)
            .and_then(|a| a.args.as_ref())
            .and_then(|args| Tuple::try_from(args.clone()).ok());
        let next_src = edit::set_attribute_arg(
            &self.src,
            attr,
            existing_args.as_ref(),
            path,
            &member,
        )?;
        self.commit(next_src)
    }

    /// Removes `path` from the matching `::attr(...)` header declaration.
    ///
    /// If removing `path` leaves the declaration with zero remaining entries
    /// (including positional arguments) and no interior comments, deletes the
    /// entire `::attr(...)` declaration line cleanly.
    pub fn remove_attribute_arg(&mut self, attr: &str, path: &[&str]) -> Result<bool, EditError> {
        let Some(next_src) = edit::remove_attribute_arg(&self.src, attr, path)? else {
            return Ok(false);
        };
        self.commit(next_src)?;
        Ok(true)
    }

    /// Removes the matching `::attr(...)` header declaration line cleanly.
    ///
    /// Returns `Ok(false)` if no matching header declaration exists.
    pub fn remove_attribute(&mut self, attr: &str) -> Result<bool, EditError> {
        let Some(next_src) = edit::remove_attribute(&self.src, attr)? else {
            return Ok(false);
        };
        self.commit(next_src)?;
        Ok(true)
    }

    fn commit(&mut self, next_src: String) -> Result<(), EditError> {
        let file = tomet_ast_parser::parse_cotomet_document(&next_src)?;
        self.src = next_src;
        self.header = file.header;
        self.body = file.body;
        Ok(())
    }
}

impl fmt::Display for Document {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.src)
    }
}

fn attribute_name_matches(attr_name: &tomet_ast::Name, written: &str) -> bool {
    match &attr_name.namespace {
        Some(ns) => {
            written
                .strip_prefix(ns.as_str())
                .and_then(|rest| rest.strip_prefix('.'))
                == Some(attr_name.name.as_str())
        }
        None => attr_name.name == written,
    }
}

fn lookup_member<'a>(bindings: &'a Bindings, path: &[&str]) -> Option<&'a Member> {
    let mut cur = bindings;
    for (i, &segment) in path.iter().enumerate() {
        let member = cur.get(segment)?;
        if i + 1 == path.len() {
            return Some(member);
        }
        cur = match member {
            Member::Scope(s) => s.bindings(),
            Member::Value(Value::Tuple(t)) if t.has_no_items() => t.bindings(),
            _ => return None,
        };
    }
    None
}
