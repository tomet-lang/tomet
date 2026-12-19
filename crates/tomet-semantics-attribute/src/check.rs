//! Validation of a document's attributes apart from any host syntax.
//!
//! Checks the positional argument count, version slots, declared versions,
//! macros, and variable definitions, and that an attribute is written in the [`Shape`] it has:
//! `(...)` alone, or `(...)` with a `{...}` body only for the one that reads one (`::blueprint`). A plural spelling the
//! singular attributes replaced (`::fields`) is reported with the name to write instead.

use tomet_ast::Value;
use tomet_scalar::Scalar;
use tomet_semantics_core::{admits, is_placeholder};
use tomet_type::{Kind, Type};

use crate::attribute::{Attribute, EntriesError};
use crate::kind::{AttributeKind, Cardinality, Host, Scope, Shape};
use crate::profile::Profile;
use crate::read::profile_names;
use crate::vars::{VarDecl, read_var_decls};

/// A problem found with a document's attributes.
///
/// Host-neutral and carries no span: a `.tmt` validator maps it back to
/// an element's span, and a `.ctmt` checker will do the same for a file header.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Problem {
    /// More arguments were supplied than the attribute takes positional slots for.
    TooManyArguments {
        attribute: &'static str,
        takes: usize,
    },
    /// An entry in an attribute's data or arguments that is malformed or invalid.
    InvalidDefinition {
        attribute: &'static str,
        name: String,
        reason: String,
    },
    /// An attribute written in a host that does not permit it; `scope` is where it may be written.
    NotForThisHost {
        attribute: &'static str,
        scope: Scope,
    },
    /// An attribute that may appear at most once was written more than once.
    ///
    /// The shared check is the one place standard attributes are counted for both
    /// `.tmt` and `.ctmt` hosts; `check_singletons_and_regions` in the validator counts
    /// only user-vocabulary attributes. `first` is the index of the first occurrence.
    Repeated {
        attribute: &'static str,
        first: usize,
    },
    /// `id` written in `::meta(...)`. `::meta` holds free attributes; what the language itself
    /// reads about a document, its identity, is the attribute `::id(...)`.
    MetaIdMoved,
    /// The `(...)` of an attribute of entries is something else: `::macro(gh)`, or a bare value
    /// among the entries, as in `::meta(2, a: 1)`. An entry needs a name:
    /// `::macro(gh: "...")`.
    ExpectedEntries { attribute: &'static str },
    /// A `[...]` that has nothing to be the prose of, or that clashes with the value.
    UnexpectedProse {
        attribute: &'static str,
        reason: &'static str,
    },
    /// A plural spelling that the singular attribute replaced: `::fields` is `::field`.
    Retired {
        written: String,
        instead: &'static str,
    },
    /// An attribute that may only be written in a blueprint document (`::kind(blueprint)`).
    BlueprintOnly { attribute: &'static str },
}

impl std::fmt::Display for Problem {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Problem::TooManyArguments { attribute, takes } => {
                write!(
                    f,
                    "`{attribute}` takes at most {takes} arguments: the name, then an optional version"
                )
            }
            Problem::InvalidDefinition {
                attribute,
                name,
                reason,
            } => write!(f, "`{name}` in `::{attribute}`: {reason}"),
            Problem::NotForThisHost { attribute, scope } => {
                write!(
                    f,
                    "`::{attribute}` may only be written in {}",
                    scope.files()
                )
            }
            Problem::Repeated { attribute, .. } => {
                write!(f, "`{attribute}` may appear once in a document")
            }
            Problem::MetaIdMoved => {
                write!(
                    f,
                    "`id` is not written in `::meta`; the identity of a document is `::id(...)`"
                )
            }
            Problem::ExpectedEntries { attribute } => {
                write!(
                    f,
                    "`::{attribute}(...)` holds `name: value` entries; found a value without a name: \
                     write `::{attribute}(name: value)`"
                )
            }
            Problem::UnexpectedProse { attribute, reason } => {
                write!(f, "`::{attribute}`: {reason}")
            }
            Problem::Retired { written, instead } => {
                write!(
                    f,
                    "`::{written}` is retired; write `::{instead}(<name>: ...)`"
                )
            }
            Problem::BlueprintOnly { attribute } => {
                write!(
                    f,
                    "`::{attribute}` may only be written in a blueprint document (`::kind(blueprint)`)"
                )
            }
        }
    }
}

/// Checks `declarations` for validity within `host`.
///
/// Returns findings paired with the index into `declarations` where each was found.
/// Non-standard attributes are ignored.
pub fn check_attributes(attributes: &[Attribute], host: Host) -> Vec<(usize, Problem)> {
    let mut problems = Vec::new();
    let mut seen_once = std::collections::HashMap::new();
    let is_blueprint = attributes.iter().any(|decl| {
        decl.kind() == Some(AttributeKind::Kind)
            && crate::read::kind_name(decl).as_deref() == Some("blueprint")
    });

    for (idx, decl) in attributes.iter().enumerate() {
        let Some(kind) = decl.kind() else {
            if let Some(instead) = decl.std_name().and_then(AttributeKind::retired) {
                problems.push((
                    idx,
                    Problem::Retired {
                        written: decl.name.clone(),
                        instead: instead.name(),
                    },
                ));
            }
            continue;
        };
        let spec = kind.spec();

        let scope = decl.scope().unwrap_or(spec.scope);
        if !scope.allows(host) {
            problems.push((
                idx,
                Problem::NotForThisHost {
                    attribute: spec.name,
                    scope,
                },
            ));
            continue;
        }

        // What is written once: the attributes a document says about itself, and the header of
        // one that has an own header form (`::blueprint(daily)`, as against registrations
        // `::blueprint(daily: @file(...))`, of which there are many).
        if spec.cardinality == Cardinality::Once || decl.is_own_header() {
            if let Some(&first_idx) = seen_once.get(&kind) {
                problems.push((
                    idx,
                    Problem::Repeated {
                        attribute: spec.name,
                        first: first_idx,
                    },
                ));
            } else {
                seen_once.insert(kind, idx);
            }
        }

        if spec.shape == Shape::Entries {
            if let Err(error) = decl.entries() {
                problems.push((idx, entries_problem(spec.name, error)));
            }
        } else if decl.prose.is_some() {
            problems.push((
                idx,
                entries_problem(spec.name, EntriesError::UnexpectedProse),
            ));
        }

        match kind {
            AttributeKind::Kind => {
                check_version_slot(idx, decl, spec.name, &mut problems);
                check_vault_kind(idx, decl, host, &mut problems);
            }
            AttributeKind::Use => {
                check_version_slot(idx, decl, spec.name, &mut problems);
            }
            AttributeKind::Version | AttributeKind::Blueprint => {
                check_declared_version(idx, decl, kind, spec.name, &mut problems);
            }
            AttributeKind::Vocabulary => {
                check_declared_version(idx, decl, kind, spec.name, &mut problems);
                check_vocabulary(idx, decl, spec.name, &mut problems);
            }
            AttributeKind::Profile => {
                check_profile(idx, decl, spec.name, &mut problems);
            }
            AttributeKind::Macro => {
                check_macros(idx, decl, spec.name, &mut problems);
            }
            AttributeKind::Var => {
                check_vars(idx, decl, spec.name, &mut problems);
            }
            AttributeKind::Field => {
                check_fields(idx, decl, spec.name, &mut problems);
            }
            AttributeKind::Meta => {
                if decl
                    .entries()
                    .is_ok_and(|entries| entries.iter().any(|(key, _)| key == "id"))
                {
                    problems.push((idx, Problem::MetaIdMoved));
                }
            }
            AttributeKind::Type if !is_blueprint => {
                problems.push((
                    idx,
                    Problem::BlueprintOnly {
                        attribute: spec.name,
                    },
                ));
            }
            _ => {}
        }
    }

    problems
}

/// What is wrong with an attribute that is not written as entries.
fn entries_problem(attribute: &'static str, error: EntriesError) -> Problem {
    match error {
        EntriesError::ValueWithoutName => Problem::ExpectedEntries { attribute },
        EntriesError::UnexpectedProse => Problem::UnexpectedProse {
            attribute,
            reason: "an attribute head takes no trailing `[...]`: prose belongs inside entries",
        },
        EntriesError::ProseAndValue => Problem::UnexpectedProse {
            attribute,
            reason: "a macro is either a string argument or a `[...]`, not both",
        },
    }
}

fn check_version_slot(
    idx: usize,
    decl: &Attribute,
    name: &'static str,
    problems: &mut Vec<(usize, Problem)>,
) {
    const TAKES: usize = 2;

    let Some(view) = decl.args_view() else {
        return;
    };

    if view.has_unaliased_unnamed() {
        problems.push((
            idx,
            Problem::TooManyArguments {
                attribute: name,
                takes: TAKES,
            },
        ));
    }

    if let Some(version) = view.get("version") {
        check_version(idx, name, version, problems);
    }
}

/// The kind that names the vault's own file, `vault.ctmt`.
pub const VAULT_KIND: &str = "vault";

/// `vault` is the kind of the vault's file and of nothing else: `vault.ctmt` that says it is of
/// another kind, and any other file that says it is a vault, say something that is not so. The file
/// name is what makes a vault, so `vault.ctmt` may leave `::kind` out.
fn check_vault_kind(
    idx: usize,
    decl: &Attribute,
    host: Host,
    problems: &mut Vec<(usize, Problem)>,
) {
    let Some(written) = crate::read::kind_name(decl) else {
        return;
    };
    let reason = match (host, written == VAULT_KIND) {
        (Host::Vault, false) => "the vault's file, `vault.ctmt`, is of kind `vault`",
        (Host::Tmt | Host::Ctmt, true) => "only the vault's file, `vault.ctmt`, is of kind `vault`",
        _ => return,
    };
    problems.push((
        idx,
        Problem::InvalidDefinition {
            attribute: "kind",
            name: written,
            reason: reason.to_string(),
        },
    ));
}

/// The version an attribute wrote, where its kind keeps it: `::version(1.10)` takes it as an
/// argument, and the header of a vocabulary or a blueprint as a named argument:
/// `::vocabulary(ns, version: "1.0.0")`, `::blueprint(writ, version: "1.0.0")`.
fn written_version(decl: &Attribute, kind: AttributeKind) -> Option<Value> {
    match kind {
        AttributeKind::Version => decl
            .args_view()
            .and_then(|view| view.get("version").cloned()),
        AttributeKind::Vocabulary | AttributeKind::Blueprint => {
            if decl.is_own_header() {
                decl.args.as_ref()?.get("version").cloned()
            } else {
                None
            }
        }
        _ => None,
    }
}

fn check_declared_version(
    idx: usize,
    decl: &Attribute,
    kind: AttributeKind,
    name: &'static str,
    problems: &mut Vec<(usize, Problem)>,
) {
    if let Some(written) = written_version(decl, kind) {
        check_version(idx, name, &written, problems);
    }
}

fn check_vocabulary(
    idx: usize,
    decl: &Attribute,
    name: &'static str,
    problems: &mut Vec<(usize, Problem)>,
) {
    let Some(tuple) = &decl.args else {
        return;
    };
    if decl.is_own_header() {
        for (key, _) in tuple.bindings().named() {
            if !matches!(key, "namespace" | "version" | "open") {
                problems.push((
                    idx,
                    Problem::InvalidDefinition {
                        attribute: name,
                        name: key.to_string(),
                        reason: "a vocabulary header takes only `namespace`, `version`, and `open`"
                            .to_string(),
                    },
                ));
            }
        }
    } else {
        for (key, _) in tuple.bindings().named() {
            problems.push((
                idx,
                Problem::InvalidDefinition {
                    attribute: name,
                    name: key.to_string(),
                    reason:
                        "a vocabulary registration takes `@file(...)` entries without keys, as \
                             `::vocabulary(@file(...))` -- the vocabulary file names its own \
                             namespace"
                            .to_string(),
                },
            ));
        }
    }
}

fn check_version(
    idx: usize,
    name: &'static str,
    written: &Value,
    problems: &mut Vec<(usize, Problem)>,
) {
    // Not known until it is evaluated (`{$ ... }`) or filled (`<$...>`).
    if is_placeholder(written) {
        return;
    }
    if let Err(mismatch) = admits(&Type::bare(Kind::Version), written) {
        problems.push((
            idx,
            Problem::InvalidDefinition {
                attribute: name,
                name: "version".to_string(),
                reason: mismatch.to_string(),
            },
        ));
    }
}

/// A `::profile` names at least one profile, and every name is one. A promise nobody can check is
/// reported, not ignored.
fn check_profile(
    idx: usize,
    decl: &Attribute,
    name: &'static str,
    problems: &mut Vec<(usize, Problem)>,
) {
    let names = profile_names(decl);
    if names.is_empty() {
        problems.push((
            idx,
            Problem::InvalidDefinition {
                attribute: name,
                name: name.to_string(),
                reason: "names at least one profile, such as `standalone`".to_string(),
            },
        ));
    }
    for written in names {
        if Profile::from_name(&written).is_none() {
            let known: Vec<String> = Profile::ALL.iter().map(|p| format!("`{p}`")).collect();
            problems.push((
                idx,
                Problem::InvalidDefinition {
                    attribute: name,
                    name: written,
                    reason: format!("not a profile; the profiles are {}", known.join(", ")),
                },
            ));
        }
    }
}

fn check_macros(
    idx: usize,
    decl: &Attribute,
    name: &'static str,
    problems: &mut Vec<(usize, Problem)>,
) {
    for (macro_name, member) in crate::read::entries(decl) {
        let reason = match member {
            tomet_ast::Member::Value(template) => macro_problem(&template),
            tomet_ast::Member::Scope(_) => {
                Some("a macro template is a string, `[ ... ]`, or an `@element[...]`".to_string())
            }
        };
        if let Some(reason) = reason {
            problems.push((
                idx,
                Problem::InvalidDefinition {
                    attribute: name,
                    name: macro_name,
                    reason,
                },
            ));
        }
    }
}

/// Why `template` cannot be a macro's, or `None` if it can. A string is a text macro. A `[ ... ]`
/// or an `@element[...]` is a block/element macro, whose only interpolations are the places
/// arguments go.
fn macro_problem(template: &Value) -> Option<String> {
    match template {
        Value::Scalar(Scalar::Text(_)) => None,
        Value::Blocks(_) | Value::Element(_) => {
            let expressions = crate::expressions_in_body(template);
            if expressions.is_empty() {
                None
            } else {
                let written: Vec<String> = expressions.iter().map(|e| format!("`{e}`")).collect();
                Some(format!(
                    "in a block or element macro `$(...)` is where an argument goes (`$(1)`, \
                     `$(name)`), not an expression; found {}",
                    written.join(", ")
                ))
            }
        }
        _ => Some(
            "a macro is a string template, such as `\"https://x/$(1)\"`, block content, such as \
             `[ @card[ $(1) ] ]`, or an element, such as `@comment[ $(1) ]`"
                .to_string(),
        ),
    }
}

fn check_vars(
    idx: usize,
    decl: &Attribute,
    name: &'static str,
    problems: &mut Vec<(usize, Problem)>,
) {
    for (var_name, var_decl) in read_var_decls(decl) {
        let reason = match var_decl {
            Err(reason) => Some(reason),
            Ok(v) => var_problem(&v),
        };
        if let Some(reason) = reason {
            problems.push((
                idx,
                Problem::InvalidDefinition {
                    attribute: name,
                    name: var_name,
                    reason,
                },
            ));
        }
    }
}

fn var_problem(decl: &VarDecl) -> Option<String> {
    let default = decl.default.as_ref()?;
    admits(&decl.ty, default)
        .err()
        .map(|err| format!("`default` is not a value of `type: {}`: {err}", decl.ty))
}

fn check_fields(
    idx: usize,
    decl: &Attribute,
    name: &'static str,
    problems: &mut Vec<(usize, Problem)>,
) {
    for (field_name, member) in &crate::read::entries(decl) {
        match member {
            tomet_ast::Member::Value(field_def) => {
                check_field_entry(idx, name, field_name, field_def, problems);
            }
            tomet_ast::Member::Scope(scope) => {
                check_field_bindings(idx, name, field_name, scope.bindings(), problems);
            }
        }
    }
}

fn is_nested_field_scope(value: &Value) -> bool {
    matches!(value, Value::Tuple(tuple) if tuple.is_empty() || !tuple.has_no_bindings())
}

fn check_field_entry(
    idx: usize,
    attribute: &'static str,
    field_path: &str,
    value: &Value,
    problems: &mut Vec<(usize, Problem)>,
) {
    let Value::Tuple(props) = value else {
        return;
    };
    check_field_bindings(idx, attribute, field_path, props.bindings(), problems);
}

fn check_field_bindings(
    idx: usize,
    attribute: &'static str,
    field_path: &str,
    bindings: &tomet_ast::Bindings,
    problems: &mut Vec<(usize, Problem)>,
) {
    for (k, member) in bindings.named() {
        match member {
            tomet_ast::Member::Scope(scope) => {
                let child_path = format!("{field_path}.{k}");
                check_field_bindings(idx, attribute, &child_path, scope.bindings(), problems);
            }
            tomet_ast::Member::Value(v) => {
                if is_nested_field_scope(v) {
                    let child_path = format!("{field_path}.{k}");
                    check_field_entry(idx, attribute, &child_path, v, problems);
                } else if k == "type"
                    && let Err(e) = tomet_semantics_core::parse_type_spec(v)
                {
                    problems.push((
                        idx,
                        Problem::InvalidDefinition {
                            attribute,
                            name: field_path.to_string(),
                            reason: e.to_string(),
                        },
                    ));
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::attribute::attributes;
    use tomet_ast::{Document, Tuple};

    fn parse(src: &str) -> Document {
        tomet_ast_parser::parse_document(src).expect("parses")
    }

    fn problems_of(src: &str) -> Vec<Problem> {
        let doc = parse(src);
        let decls: Vec<_> = attributes(&doc)
            .into_iter()
            .map(|found| found.attribute)
            .collect();
        check_attributes(&decls, Host::Tmt)
            .into_iter()
            .map(|(_, problem)| problem)
            .collect()
    }

    #[test]
    fn a_profile_must_name_profiles_that_exist() {
        assert!(problems_of("::profile(oneline, standalone)\n").is_empty());
        assert!(problems_of("::profile(standalone)\n").is_empty());

        let found = problems_of("::profile(oneline, pure)\n");
        assert_eq!(
            found,
            [Problem::InvalidDefinition {
                attribute: "profile",
                name: "pure".into(),
                reason: "not a profile; the profiles are `oneline`, `standalone`".into(),
            }]
        );
        assert_eq!(
            found[0].to_string(),
            "`pure` in `::profile`: not a profile; the profiles are `oneline`, `standalone`"
        );

        // Naming none is not a promise either.
        assert_eq!(problems_of("::profile()\n").len(), 1);
    }

    #[test]
    fn a_second_profile_declaration_is_reported_and_a_ctmt_file_is_not_given_one() {
        let found = problems_of("::profile(oneline)\n::profile(standalone)\n");
        assert_eq!(
            found,
            [Problem::Repeated {
                attribute: "profile",
                first: 0
            }]
        );

        let doc = parse("::profile(standalone)\n");
        let decls: Vec<_> = attributes(&doc)
            .into_iter()
            .map(|found| found.attribute)
            .collect();
        assert_eq!(
            check_attributes(&decls, Host::Ctmt)
                .into_iter()
                .map(|(_, problem)| problem)
                .collect::<Vec<_>>(),
            [Problem::NotForThisHost {
                attribute: "profile",
                scope: Scope::TMT,
            }]
        );
    }

    #[test]
    fn version_slot_valid_and_invalid() {
        let good_kind = Attribute::new(
            "kind",
            Some(Tuple::from_named([
                ("kind".into(), Value::Scalar(Scalar::Text("note".into()))),
                ("version".into(), Value::Scalar(Scalar::Int(1))),
            ])),
        );
        let problems = check_attributes(&[good_kind], Host::Tmt);
        assert!(problems.is_empty());

        let bad_version = Attribute::new(
            "kind",
            Some(Tuple::from_named([
                ("kind".into(), Value::Scalar(Scalar::Text("note".into()))),
                ("version".into(), Value::Scalar(Scalar::Text("abc".into()))),
            ])),
        );
        let problems = check_attributes(&[bad_version], Host::Tmt);
        assert_eq!(problems.len(), 1);
        assert_eq!(
            problems[0].1,
            Problem::InvalidDefinition {
                attribute: "kind",
                name: "version".into(),
                reason: "the text \"abc\" is not a version such as `1.10.0`".into(),
            }
        );
        assert_eq!(
            problems[0].1.to_string(),
            "`version` in `::kind`: the text \"abc\" is not a version such as `1.10.0`"
        );

        let mut too_many_tuple = Tuple::from_named([
            ("target".into(), Value::Scalar(Scalar::Text("deck".into()))),
            ("version".into(), Value::Scalar(Scalar::Int(1))),
        ]);
        too_many_tuple
            .try_push_item(Value::Scalar(Scalar::Int(2)))
            .unwrap();
        let too_many_args = Attribute::new("use", Some(too_many_tuple));
        let problems = check_attributes(&[too_many_args], Host::Tmt);
        assert_eq!(problems.len(), 1);
        assert_eq!(
            problems[0].1,
            Problem::TooManyArguments {
                attribute: "use",
                takes: 2,
            }
        );
        assert_eq!(
            problems[0].1.to_string(),
            "`use` takes at most 2 arguments: the name, then an optional version"
        );
    }

    #[test]
    fn kind_use_and_version_accept_and_reject_the_same_values() {
        let accepted = [
            "1",
            "0",
            "1.0",
            "1.10",
            "1.0.0",
            "\"1.0.0\"",
            "1.0.0-beta",
            "1.0.0+5",
        ];
        assert!(problems_of("::use(ns)\n").is_empty());
        for ver in accepted {
            for src in [
                format!("::kind(note, {ver})\n"),
                format!("::kind(note, version: {ver})\n"),
                format!("::use(ns, {ver})\n"),
                format!("::use(ns, version: {ver})\n"),
                format!("::version({ver})\n"),
            ] {
                assert!(
                    problems_of(&src).is_empty(),
                    "{src}: {:?}",
                    problems_of(&src)
                );
            }
        }

        let rejected = [
            ("-1", "the integer `-1` is not a version such as `1.10.0`"),
            ("abc", "the text \"abc\" is not a version such as `1.10.0`"),
            (
                "\"1.\"",
                "the text \"1.\" is not a version such as `1.10.0`",
            ),
            (
                "\".1\"",
                "the text \".1\" is not a version such as `1.10.0`",
            ),
            (
                "\"1..2\"",
                "the text \"1..2\" is not a version such as `1.10.0`",
            ),
            ("\"\"", "the text \"\" is not a version such as `1.10.0`"),
            ("true", "`true` is not a version such as `1.10.0`"),
            ("(1, 2)", "a list is not a version such as `1.10.0`"),
            ("none", "`none` is not a version such as `1.10.0`"),
        ];
        for (ver, expected_reason) in rejected {
            for (decl, src) in [
                ("kind", format!("::kind(note, {ver})\n")),
                ("kind", format!("::kind(note, version: {ver})\n")),
                ("use", format!("::use(ns, {ver})\n")),
                ("use", format!("::use(ns, version: {ver})\n")),
                ("version", format!("::version({ver})\n")),
            ] {
                assert_eq!(
                    problems_of(&src),
                    [Problem::InvalidDefinition {
                        attribute: decl,
                        name: "version".into(),
                        reason: expected_reason.into(),
                    }],
                    "{src}"
                );
            }
        }
    }

    #[test]
    fn declared_versions_held_to_version_type() {
        let good_ver = Attribute::new(
            "version",
            Some(Tuple::from_named([(
                "version".into(),
                Value::Scalar(Scalar::Float(1.10)),
            )])),
        );
        assert!(check_attributes(&[good_ver], Host::Tmt).is_empty());

        let good_prerelease = Attribute::new(
            "version",
            Some(Tuple::from_named([(
                "version".into(),
                Value::Scalar(Scalar::Text("1.0-beta".into())),
            )])),
        );
        assert!(check_attributes(&[good_prerelease], Host::Tmt).is_empty());

        let bad_ver = Attribute::new(
            "version",
            Some(Tuple::from_named([(
                "version".into(),
                Value::Scalar(Scalar::Text("1.0.0_beta".into())),
            )])),
        );
        let problems = check_attributes(&[bad_ver], Host::Tmt);
        assert_eq!(problems.len(), 1);
        assert!(matches!(
            &problems[0].1,
            Problem::InvalidDefinition { attribute: "version", name, .. } if name == "version"
        ));
    }

    #[test]
    fn declared_versions_in_vocabulary_and_blueprint() {
        let bad = |name: &str, version: &str| {
            let src = match name {
                "vocabulary" => format!("::vocabulary(deck, version: {version})\n"),
                _ => format!("::blueprint(note, version: {version})\n"),
            };
            problems_of(&src)
        };
        for name in ["vocabulary", "blueprint"] {
            assert_eq!(
                bad(name, "abc"),
                [Problem::InvalidDefinition {
                    attribute: if name == "vocabulary" {
                        "vocabulary"
                    } else {
                        "blueprint"
                    },
                    name: "version".into(),
                    reason: "the text \"abc\" is not a version such as `1.10.0`".into(),
                }]
            );
            assert!(bad(name, "1.10").is_empty(), "{name}");
        }
    }

    #[test]
    fn unevaluated_expressions_in_version_are_skipped() {
        for src in [
            "::kind(note, $(expr.ver))\n",
            "::kind(note, <$version>)\n",
            "::use(deck, $(expr.ver))\n",
            "::use(deck, <$version>)\n",
            "::version($(expr.ver))\n",
            "::vocabulary(deck, version: $(expr.ver))\n",
            "::blueprint(note, version: $(expr.ver))\n",
        ] {
            let doc = parse(src);
            let decls: Vec<_> = attributes(&doc).into_iter().map(|f| f.attribute).collect();
            assert!(check_attributes(&decls, Host::Tmt).is_empty(), "{src}");
        }
    }

    #[test]
    fn a_block_macro_may_hold_only_places_for_arguments() {
        let doc = parse(
            "::macro(ok: [ @card(title: $(1))[ $(who) ] ], bad: [ $(a.b) and $f(1) $(1) ])\n",
        );
        let decls: Vec<_> = attributes(&doc).into_iter().map(|f| f.attribute).collect();
        let problems = check_attributes(&decls, Host::Tmt);
        assert_eq!(problems.len(), 1, "{problems:?}");
        let Problem::InvalidDefinition { name, reason, .. } = &problems[0].1 else {
            panic!("expected an invalid definition, got {:?}", problems[0].1);
        };
        assert_eq!(name, "bad");
        // What follows "found" is the expressions, and `$(1)` is a place, not one of them.
        assert_eq!(reason.split("found ").nth(1), Some("`$(a.b)`, `$f(1)`"));
    }

    #[test]
    fn an_element_macro_is_accepted_and_may_hold_only_places_for_arguments() {
        let doc = parse(
            "::macro(\n  \
             generated_by: @comment[ Generated from $(1). Edit that, then `tomet export .`. ]\n  \
             card: @card(title: $(1), kind: $(kind))[ $(who) ]\n  \
             bad_arg: @card(title: $(a.b))[ $(1) ]\n  \
             bad_body: @card(title: $(1)){ k: $(x.y) }[ $f(1) $(2) ]\n\
             )\n",
        );
        let decls: Vec<_> = attributes(&doc).into_iter().map(|f| f.attribute).collect();
        let problems = check_attributes(&decls, Host::Tmt);
        assert_eq!(problems.len(), 2, "{problems:?}");
        let Problem::InvalidDefinition {
            name: n0,
            reason: r0,
            ..
        } = &problems[0].1
        else {
            panic!("expected an invalid definition, got {:?}", problems[0].1);
        };
        assert_eq!(n0, "bad_arg");
        assert_eq!(r0.split("found ").nth(1), Some("`$(a.b)`"));
        let Problem::InvalidDefinition {
            name: n1,
            reason: r1,
            ..
        } = &problems[1].1
        else {
            panic!("expected an invalid definition, got {:?}", problems[1].1);
        };
        assert_eq!(n1, "bad_body");
        assert_eq!(r1.split("found ").nth(1), Some("`$(x.y)`, `$f(1)`"));
    }

    #[test]
    fn macros_and_vars_checks() {
        let bad_macro = Attribute::new(
            "macro",
            Some(Tuple::from_named([(
                "gh".into(),
                Value::Scalar(Scalar::Int(42)),
            )])),
        );
        let problems = check_attributes(&[bad_macro], Host::Tmt);
        assert_eq!(problems.len(), 1);
        assert_eq!(
            problems[0].1,
            Problem::InvalidDefinition {
                attribute: "macro",
                name: "gh".into(),
                reason: "a macro is a string template, such as `\"https://x/$(1)\"`, block \
                         content, such as `[ @card[ $(1) ] ]`, or an element, such as \
                         `@comment[ $(1) ]`"
                    .into(),
            }
        );

        let bad_var = Attribute::new(
            "var",
            Some(Tuple::from_named([(
                "n".into(),
                Value::Tuple(Tuple::from_named([
                    ("type".into(), Value::Scalar(Scalar::Text("int".into()))),
                    ("default".into(), Value::Scalar(Scalar::Text("3".into()))),
                ])),
            )])),
        );
        let problems = check_attributes(&[bad_var], Host::Tmt);
        assert_eq!(problems.len(), 1);
        assert_eq!(
            problems[0].1,
            Problem::InvalidDefinition {
                attribute: "var",
                name: "n".into(),
                reason: "`default` is not a value of `type: int`: the text \"3\" is not an integer"
                    .into(),
            }
        );
    }

    #[test]
    fn parsed_document_checked_through_declarations() {
        let doc = parse("::kind(note, abc)\n::use(deck, 1, 2)\n");
        let found = attributes(&doc);
        let decls: Vec<_> = found.into_iter().map(|f| f.attribute).collect();
        let problems = check_attributes(&decls, Host::Tmt);
        assert_eq!(problems.len(), 2);
        assert_eq!(
            problems[0],
            (
                0,
                Problem::InvalidDefinition {
                    attribute: "kind",
                    name: "version".into(),
                    reason: "the text \"abc\" is not a version such as `1.10.0`".into(),
                }
            )
        );
        assert_eq!(
            problems[1],
            (
                1,
                Problem::TooManyArguments {
                    attribute: "use",
                    takes: 2,
                }
            )
        );
    }

    #[test]
    fn scope_checks_for_host() {
        let use_decl = Attribute::new(
            "use",
            Some(Tuple::from_named([(
                "target".into(),
                Value::Scalar(Scalar::Text("deck".into())),
            )])),
        );
        // `use` is written anywhere
        assert!(check_attributes(std::slice::from_ref(&use_decl), Host::Tmt).is_empty());
        assert!(check_attributes(&[use_decl], Host::Ctmt).is_empty());

        let export_decl = Attribute::new(
            "export",
            Some(Tuple::from_named([(
                "type".into(),
                Value::Scalar(Scalar::Text("commonmark".into())),
            )])),
        );
        // `export` is a document's alone
        assert!(check_attributes(std::slice::from_ref(&export_decl), Host::Tmt).is_empty());
        let problems = check_attributes(&[export_decl], Host::Ctmt);
        assert_eq!(problems.len(), 1);
        assert_eq!(
            problems[0].1,
            Problem::NotForThisHost {
                attribute: "export",
                scope: Scope::TMT,
            }
        );
    }

    #[test]
    fn repeated_singletons_are_reported() {
        let meta1 = Attribute::new(
            "id",
            Some(Tuple::from_unnamed([Value::Scalar(Scalar::Text(
                "a".into(),
            ))])),
        );
        let meta2 = Attribute::new(
            "id",
            Some(Tuple::from_unnamed([Value::Scalar(Scalar::Text(
                "b".into(),
            ))])),
        );
        let problems = check_attributes(&[meta1, meta2], Host::Ctmt);
        assert_eq!(problems.len(), 1);
        assert_eq!(
            problems[0],
            (
                1,
                Problem::Repeated {
                    attribute: "id",
                    first: 0,
                }
            )
        );
        assert_eq!(
            problems[0].1.to_string(),
            "`id` may appear once in a document"
        );

        // Many cardinality is allowed to repeat
        let use1 = Attribute::new(
            "use",
            Some(Tuple::from_named([(
                "target".into(),
                Value::Scalar(Scalar::Text("a".into())),
            )])),
        );
        let use2 = Attribute::new(
            "use",
            Some(Tuple::from_named([(
                "target".into(),
                Value::Scalar(Scalar::Text("b".into())),
            )])),
        );
        let problems = check_attributes(&[use1, use2], Host::Tmt);
        assert!(problems.is_empty());
    }

    #[test]
    fn fields_type_declaration_validation() {
        let valid = problems_of("::field(tags: (type: list(string)))\n");
        assert!(valid.is_empty(), "{valid:?}");

        let invalid = problems_of("::field(owner: (type: person))\n");
        assert_eq!(invalid.len(), 1);
        assert!(matches!(
            &invalid[0],
            Problem::InvalidDefinition {
                attribute: "field",
                name,
                reason,
            } if name == "owner" && reason.contains("`person` is not a type")
        ));
    }

    #[test]
    fn dotted_and_nested_field_scopes_validate_types() {
        for valid_src in [
            "::field(url.wiki { type: list(string) })\n",
            "::field(url { wiki { type: list(string) } })\n",
            "::field(url.wiki: (type: list(string)))\n",
            "::field(doc.type { type: string })\n",
        ] {
            let valid = problems_of(valid_src);
            assert!(valid.is_empty(), "{valid_src}: {valid:?}");
        }

        for (invalid_src, expected_name) in [
            ("::field(url.wiki { type: unknown })\n", "url.wiki"),
            ("::field(url { wiki { type: unknown } })\n", "url.wiki"),
            ("::field(url.wiki: (type: unknown))\n", "url.wiki"),
            ("::field(doc.type { type: unknown })\n", "doc.type"),
        ] {
            let invalid = problems_of(invalid_src);
            assert_eq!(invalid.len(), 1, "{invalid_src}: {invalid:?}");
            assert!(
                matches!(
                    &invalid[0],
                    Problem::InvalidDefinition {
                        attribute: "field",
                        name,
                        reason,
                    } if name == expected_name && reason.contains("`unknown` is not a type")
                ),
                "{invalid_src}: {invalid:?}"
            );
        }
    }

    #[test]
    fn a_meta_id_is_reported_wherever_it_is_written_in_the_parentheses() {
        assert_eq!(problems_of("::meta(id: x)\n"), [Problem::MetaIdMoved]);
        assert_eq!(
            problems_of("::meta(title: T, id: x)\n"),
            [Problem::MetaIdMoved]
        );
        assert!(problems_of("::meta(title: T)\n").is_empty());
        assert!(problems_of("::meta()\n").is_empty());
    }

    #[test]
    fn the_blueprint_header_says_its_version_in_its_parentheses() {
        assert!(problems_of("::blueprint(note, version: \"1.0.0\")\n").is_empty());
    }

    #[test]
    fn a_dictionary_header_and_registration_are_both_parentheses() {
        assert!(problems_of("::dictionary(tomet)\n").is_empty());
        assert!(
            problems_in("::dictionary(tomet: @file(tomet.dict.tmt))\n", Host::Vault).is_empty()
        );
    }

    #[test]
    fn a_vocabulary_header_names_itself_positionally_and_registers_as_file_list() {
        assert!(problems_of("::vocabulary(deck, version: \"0.1.0\")\n").is_empty());
        assert!(
            problems_of("::vocabulary(namespace: deck, version: \"0.1.0\", open: true)\n")
                .is_empty()
        );
        assert!(
            problems_in(
                "::vocabulary(@file(deck@0.1.0.vocabulary.tmt))\n",
                Host::Vault
            )
            .is_empty()
        );
        assert!(
            problems_in(
                "::vocabulary(@file(writ@0.1.0.vocabulary.tmt), @file(writ@0.2.0.vocabulary.tmt))\n",
                Host::Vault
            )
            .is_empty()
        );
        assert_eq!(
            problems_in(
                "::vocabulary(deck: @file(deck.vocabulary.tmt))\n",
                Host::Vault
            ),
            [Problem::InvalidDefinition {
                attribute: "vocabulary",
                name: "deck".into(),
                reason: "a vocabulary registration takes `@file(...)` entries without keys, as \
                         `::vocabulary(@file(...))` -- the vocabulary file names its own namespace"
                    .into(),
            }]
        );
    }

    #[test]
    fn the_parentheses_of_an_entries_declaration_hold_entries() {
        assert!(problems_of("::macro()\n").is_empty());
        assert!(problems_of("::meta(a: 1, b: 2)\n").is_empty());
        for (src, host) in [
            ("::macro(gh)\n", Host::Tmt),
            ("::meta(2, a: 1)\n", Host::Tmt),
            ("::workspace(x)\n", Host::Vault),
        ] {
            let found = problems_in(src, host);
            assert_eq!(found.len(), 1, "{src}: {found:?}");
            assert!(
                matches!(found[0], Problem::ExpectedEntries { .. }),
                "{src}: {found:?}"
            );
        }
        assert_eq!(
            problems_of("::meta(1)\n")[0].to_string(),
            "`::meta(...)` holds `name: value` entries; found a value without a name: \
             write `::meta(name: value)`"
        );
    }

    #[test]
    fn declarations_are_checked() {
        for (src, host) in [
            ("::macro(gh: \"https://x/$(1)\")\n", Host::Tmt),
            ("::field(url.wiki: (type: list(string)))\n", Host::Tmt),
            ("::var(n: (type: int, default: 3))\n", Host::Tmt),
            ("::workspace(ignore: (\"target\", \".git\"))\n", Host::Vault),
            ("::cache(dir: \".tomet/cache\", local: true)\n", Host::Vault),
            ("::format(table: (max_col_width: 50))\n", Host::Tmt),
            (
                "::blueprint(daily: @file(daily.blueprint.tmt))\n",
                Host::Vault,
            ),
            (
                "::vocabulary(@file(deck@0.1.0.vocabulary.tmt))\n",
                Host::Vault,
            ),
            ("::dictionary(tomet: @file(tomet.dict.tmt))\n", Host::Vault),
            ("::element(card: (display: block))\n", Host::Tmt),
        ] {
            let found = problems_in(src, host);
            assert!(found.is_empty(), "{src}: {found:?}");
        }
        // Invalid definitions are found.
        for src in ["::field(owner: (type: person))\n"] {
            let found = problems_of(src);
            assert!(
                matches!(&found[..], [Problem::InvalidDefinition { name, .. }] if name == "owner"),
                "{src}: {found:?}"
            );
        }
    }

    #[test]
    fn the_registrations_are_many_and_the_header_of_a_blueprint_is_one() {
        assert!(
            problems_in(
                "::blueprint(a: @file(a.tmt), b: @file(b.tmt))\n",
                Host::Vault
            )
            .is_empty()
        );
        assert!(
            problems_of("::format(meta: (always_newline: true), table: (max_col_width: 50))\n")
                .is_empty()
        );
        assert_eq!(
            problems_of("::blueprint(a)\n::blueprint(b)\n"),
            [Problem::Repeated {
                attribute: "blueprint",
                first: 0
            }]
        );
        // A registration beside the header is not a second header: it is a registration, which a
        // blueprint does not write.
        assert_eq!(
            problems_of("::blueprint(a)\n::blueprint(b: @file(b.tmt))\n"),
            [Problem::NotForThisHost {
                attribute: "blueprint",
                scope: Scope::VAULT,
            }]
        );
    }

    #[test]
    fn a_prose_goes_where_it_describes_something() {
        // Nowhere to attach it when placed directly on an attribute head.
        for src in [
            "::field(author: (type: string))[ x ]\n",
            "::kind(note)[ x ]\n",
            "::element(card: (display: block))[ x ]\n",
        ] {
            let found = problems_of(src);
            assert_eq!(found.len(), 1, "{src}: {found:?}");
            assert!(
                matches!(found[0], Problem::UnexpectedProse { .. }),
                "{src}: {found:?}"
            );
        }
    }

    #[test]
    fn a_plural_declaration_says_what_to_write_instead() {
        let found = problems_of("::fields(a: (type: string))\n");
        assert!(
            found.is_empty(),
            "a retired name is not a standard one: {found:?}"
        );

        let doc = parse("::fields(a: (type: string))\n::macros(m: \"x\")\n");
        let decls: Vec<_> = doc.header.iter().filter_map(Attribute::from_ast).collect();
        let found = check_attributes(&decls, Host::Tmt);
        assert_eq!(
            found,
            [
                (
                    0,
                    Problem::Retired {
                        written: "fields".into(),
                        instead: "field"
                    }
                ),
                (
                    1,
                    Problem::Retired {
                        written: "macros".into(),
                        instead: "macro"
                    }
                ),
            ]
        );
        assert_eq!(
            found[0].1.to_string(),
            "`::fields` is retired; write `::field(<name>: ...)`"
        );
    }

    #[test]
    fn cache_declaration_accepts_entries_and_rejects_duplicates() {
        assert!(
            problems_in("::cache(dir: \".tomet/cache\", local: true)\n", Host::Vault).is_empty()
        );
        assert!(problems_in("::cache(local: false)\n", Host::Vault).is_empty());
        assert_eq!(
            problems_in(
                "::cache(dir: \".tomet/cache\")\n::cache(local: true)\n",
                Host::Vault
            ),
            [Problem::Repeated {
                attribute: "cache",
                first: 0,
            }]
        );
        assert_eq!(
            problems_in("::cache(\"not-an-entry\")\n", Host::Vault),
            [Problem::ExpectedEntries { attribute: "cache" }]
        );
    }

    #[test]
    fn type_declaration_is_blueprint_only_and_takes_entries() {
        let blueprint_src =
            "::kind(blueprint)\n::type(entry: (<$string>: <$int>))\n::type(other: <$bool>)\n";
        let doc = parse(blueprint_src);
        let decls: Vec<_> = attributes(&doc).into_iter().map(|f| f.attribute).collect();
        assert!(check_attributes(&decls, Host::Tmt).is_empty());
        assert!(check_attributes(&decls, Host::Ctmt).is_empty());

        // Outside a blueprint document (either another ::kind or no ::kind), ::type is rejected.
        for src in [
            "::type(entry: <$string>)\n",
            "::kind(note)\n::type(entry: <$string>)\n",
        ] {
            let doc = parse(src);
            let decls: Vec<_> = attributes(&doc).into_iter().map(|f| f.attribute).collect();
            for host in [Host::Tmt, Host::Ctmt] {
                let found: Vec<_> = check_attributes(&decls, host)
                    .into_iter()
                    .map(|(_, p)| p)
                    .collect();
                assert_eq!(
                    found,
                    [Problem::BlueprintOnly { attribute: "type" }],
                    "{src:?} on {host:?}"
                );
            }
        }

        // Positional argument in ::type(...) is rejected even in a blueprint.
        assert_eq!(
            problems_of("::kind(blueprint)\n::type(bare)\n"),
            [Problem::ExpectedEntries { attribute: "type" }]
        );
    }
    fn problems_in(src: &str, host: Host) -> Vec<Problem> {
        let doc = parse(src);
        let decls: Vec<_> = attributes(&doc).into_iter().map(|f| f.attribute).collect();
        check_attributes(&decls, host)
            .into_iter()
            .map(|(_, problem)| problem)
            .collect()
    }

    #[test]
    fn what_governs_the_whole_vault_is_written_in_vault_ctmt() {
        let src = "::workspace(ignore: (\"target\"))\n::cache(dir: \".tomet/cache\")\n";
        assert!(problems_in(src, Host::Vault).is_empty());
        for host in [Host::Tmt, Host::Ctmt] {
            assert_eq!(
                problems_in(src, host),
                [
                    Problem::NotForThisHost {
                        attribute: "workspace",
                        scope: Scope::VAULT,
                    },
                    Problem::NotForThisHost {
                        attribute: "cache",
                        scope: Scope::VAULT,
                    },
                ],
                "{host:?}"
            );
        }
        assert_eq!(
            problems_in("::workspace(ignore: (\"x\"))\n", Host::Tmt)[0].to_string(),
            "`::workspace` may only be written in `vault.ctmt`"
        );
    }

    #[test]
    fn a_registration_is_the_vaults_and_a_header_is_not() {
        let registrations = "::blueprint(daily: @file(daily.blueprint.tmt))\n\
                             ::vocabulary(@file(deck.vocabulary.tmt))\n\
                             ::dictionary(tomet: @file(tomet.dict.tmt))\n";
        assert!(problems_in(registrations, Host::Vault).is_empty());
        let found = problems_in(registrations, Host::Tmt);
        assert_eq!(found.len(), 3, "{found:?}");
        assert!(found.iter().all(|p| matches!(
            p,
            Problem::NotForThisHost {
                scope: Scope::VAULT,
                ..
            }
        )));

        // The headers name the file they are written in, and `vault.ctmt` is none of those.
        assert!(problems_in("::blueprint(daily)\n", Host::Tmt).is_empty());
        assert!(problems_in("::blueprint(daily)\n", Host::Ctmt).is_empty());
        assert!(problems_in("::vocabulary(deck, version: \"0.1.0\")\n", Host::Tmt).is_empty());
        assert_eq!(
            problems_in("::blueprint(daily)\n", Host::Vault),
            [Problem::NotForThisHost {
                attribute: "blueprint",
                scope: Scope::TMT.or(Scope::CTMT),
            }]
        );
    }

    #[test]
    fn a_field_is_declared_by_the_vault_or_a_document_and_not_by_other_data() {
        let src = "::field(author: (type: string))\n";
        assert!(problems_in(src, Host::Vault).is_empty());
        assert!(problems_in(src, Host::Tmt).is_empty());
        assert_eq!(
            problems_in(src, Host::Ctmt),
            [Problem::NotForThisHost {
                attribute: "field",
                scope: Scope::TMT.or(Scope::VAULT),
            }]
        );
    }

    #[test]
    fn vault_is_the_kind_of_the_vaults_file_and_of_nothing_else() {
        assert!(problems_in("::kind(vault)\n", Host::Vault).is_empty());
        assert!(
            problems_in("::id(home)\n", Host::Vault).is_empty(),
            "the kind may be left out"
        );
        assert_eq!(
            problems_in("::kind(note)\n", Host::Vault),
            [Problem::InvalidDefinition {
                attribute: "kind",
                name: "note".into(),
                reason: "the vault's file, `vault.ctmt`, is of kind `vault`".into(),
            }]
        );
        for host in [Host::Tmt, Host::Ctmt] {
            assert_eq!(
                problems_in("::kind(vault)\n", host),
                [Problem::InvalidDefinition {
                    attribute: "kind",
                    name: "vault".into(),
                    reason: "only the vault's file, `vault.ctmt`, is of kind `vault`".into(),
                }],
                "{host:?}"
            );
        }
    }
}
