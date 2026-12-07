//! =[ tomet-attribute ]
//!
//! What a document's attributes mean: `::kind`, `::version`, `::meta`, `::macro`, `::var` and
//! the rest of the standard ones, apart from what body elements and vocabularies mean.
//!
//! =[ Architecture & Responsibilities ]
//!
//! - (Attribute means `::attribute`)
//!   | An attribute is a `::name(args)` at the top of a document, about the document
//!   | rather than in it; only the header of `::blueprint` adds a `{meta}`
//!   | body to it. (A dictionary's terms are blocks of the document body, not meta of its header.) This crate is that and only that: a datetime, a type or an
//!   | expression is another concept and lives elsewhere.
//! - (Singular names, grouped under the name)
//!   | Every name is singular, and what an attribute holds is written grouped under the name,
//!   | `::field(author: ( type: string ))`. [`Attribute::entries`] is the one place that extracts
//!   | entries, so every reader sees the same entries. The plural spellings (`::fields`) are
//!   | retired and reported as such ([`Problem::Retired`]).
//! - (Shape here, meaning injected)
//!   | [`AttributeKind`] is the closed list of the standard attributes. Each has a [`Spec`]: its
//!   | positional slots, whether it may be written once or many times, where it may be written
//!   | ([`Scope`]), and what its parentheses hold ([`Shape`]). Reading and checking the ones both hosts have (`kind id version meta macro
//!   | var use`) is here. Standard attributes are counted here, in one place for both hosts; the
//!   | validator's singleton check covers only user-vocabulary elements. What the host-resolved
//!   | ones *do* -- `use` binds a vocabulary, `blueprint` is instantiated, `config` fills the
//!   | settings -- stays with the host, which matches on [`AttributeKind`]. This crate never calls the
//!   | host back.
//! - (A leaf)
//!   | It depends on [`tomet_ast`] for [`Value`], [`Element`] and [`Document`], on
//!   | [`tomet_tree`] to walk a file's top level, and on [`tomet_type`] for the types a
//!   | `::var` entry names. It does not know a body element, a vocabulary or a vault.
//! - (Two hosts, one input)
//!   | A `.tmt` document gives its attributes as [`Attribute`]s through
//!   | [`Attribute::from_ast`]; a `.ctmt` file's header gives the same three things, a
//!   | name, `(args)` and `{meta}`. The readers see only that.
//!
//! =[ Not here ]
//!
//! - `::rule(...)`, a document-level rule: it exists as a name in a design memo only. `::rule`,
//!   the connect on an element, is another concept.
//! - A vocabulary's own attributes (`::character`): its `::attribute` table declares them.
//! - AST-anchored diagnostics with source spans: they live in `tomet-validator-core`, which
//!   maps [`Problem`] back to an element's span.

pub use tomet_ast::{Document, Element, Value};

mod attribute;
mod check;
mod kind;
mod macros;
mod profile;
mod read;
mod vars;

pub use attribute::{Attribute, EntriesError, Found, attributes, attributes_from_header};
pub use check::{Problem, check_attributes};
pub use kind::{AttributeKind, Cardinality, Host, Prose, Scope, Shape, Spec};
pub use macros::{Arity, Placeholder, expressions_in_body, is_ident_placeholder, placeholder_of};
pub use profile::Profile;
pub use read::{
    blueprint_target, dictionary_name, document_blueprint, document_dictionary, document_entries,
    document_id, document_kind, document_kind_version, document_macros, document_meta,
    document_profiles, document_vars, document_version, document_vocabulary,
    document_vocabulary_entries, document_vocabulary_version, id_name, is_blueprint, kind_name,
    kind_version, macros, meta, profile_names, version_string, vocabulary_files,
    vocabulary_namespace, vocabulary_version,
};
pub use vars::{VAR_KEYS, VarDecl, read_var_decls};
