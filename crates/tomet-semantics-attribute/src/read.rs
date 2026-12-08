//! Reading what the standard attributes say, from a [`Attribute`] or from a whole document.
//!
//! One reader per thing an attribute states. The `document_*` functions are the same readers
//! applied to the first (or every) declaration of that name at the top of a [`Document`].

use std::collections::BTreeMap;

use tomet_ast::{Document, Tuple, Value};
use tomet_tree::ValueExt;

use crate::attribute::{Attribute, attributes};
use crate::kind::AttributeKind;
use crate::profile::Profile;
use crate::vars::{VarDecl, read_var_decls};

/// The name of the kind a `::kind(...)` declares: `::kind(j.daily)` or `::kind(kind: j.daily)`.
///
/// The second positional slot, the version of the kind's definition, is not part of the name.
pub fn kind_name(attribute: &Attribute) -> Option<String> {
    let args = attribute.args_view()?;
    args.get("kind").and_then(text)
}

/// The version of the kind a `::kind(name, 0.1.0)` or `::kind(name, version: "0.1.0")` asks for.
pub fn kind_version(attribute: &Attribute) -> Option<tomet_type::Version> {
    let args = attribute.args_view()?;
    let raw = scalar_text_or_debug(args.get("version")?);
    tomet_type::Version::parse(&raw)
}

/// The identity a `::id(...)` declares: `::id(std.config)` or `::id(id: std.config)`.
///
/// `None` when it is not written as text, such as `::id($uuid())` before it is evaluated.
pub fn id_name(attribute: &Attribute) -> Option<String> {
    let args = attribute.args_view()?;
    args.get("id").and_then(text)
}

/// The kind of document a `::blueprint(X)` or `::blueprint(target: X)` is for.
pub fn blueprint_target(attribute: &Attribute) -> Option<String> {
    let args = attribute.args_view()?;
    args.get("target").and_then(text)
}

/// The name a `::dictionary(tomet)` or `::dictionary(name: tomet)` gives its dictionary; a term is mentioned
/// through it (`@term(tomet#vault-config)`).
pub fn dictionary_name(attribute: &Attribute) -> Option<String> {
    let args = attribute.args_view()?;
    args.get("name").and_then(text)
}

/// The namespace a `::vocabulary(ns)` gives its vocabulary.
pub fn vocabulary_namespace(attribute: &Attribute) -> Option<String> {
    let args = attribute.args_view()?;
    args.get("namespace").and_then(text)
}

/// The version a vocabulary declares in its `::vocabulary(ns, version: "0.1.0")` header.
pub fn vocabulary_version(attribute: &Attribute) -> Option<tomet_type::Version> {
    if !attribute.is_own_header() {
        return None;
    }
    let args = attribute.args.as_ref()?;
    let raw = scalar_text_or_debug(args.get("version")?);
    tomet_type::Version::parse(&raw)
}

/// The `@file(...)` values a registration `::vocabulary(@file(...), ...)` holds, in the order written.
///
/// Empty for a vocabulary document's own header (`::vocabulary(ns, version: "0.1.0")`).
pub fn vocabulary_files(attribute: &Attribute) -> Vec<Value> {
    if attribute.is_own_header() {
        return Vec::new();
    }
    match &attribute.args {
        Some(tuple) => tuple.unnamed().cloned().collect(),
        None => Vec::new(),
    }
}

/// The names a `::profile(...)` is written with, as written and in order: `::profile(oneline, standalone)` is
/// `oneline` and `standalone`. A name that is not a profile is returned too (the checker reports it); a
/// value that is not text comes back as the text it prints as.
///
/// There is no slot to bind the arguments to, so they arrive as the reader left them: a tuple of unnamed
/// entries (or one entry). An entry written `key: value` is not a bare name; its key
/// is returned, so that it is reported like any other name that is not a profile.
pub fn profile_names(attribute: &Attribute) -> Vec<String> {
    match attribute.args_view() {
        None => Vec::new(),
        Some(view) => {
            let tuple = view.tuple();
            let mut names = Vec::with_capacity(tuple.len());
            for (i, val) in tuple.items().iter().enumerate() {
                match view.entry_alias(i) {
                    None => names.push(scalar_text_or_debug(val)),
                    Some(name) => names.push(name.to_string()),
                }
            }
            for (key, _) in tuple.bindings().entries() {
                names.push(key.to_string());
            }
            names
        }
    }
}

/// The version a `::version(...)` declares, as written: `::version(1.10)` is `"1.10"`, not `"1.1"`.
pub fn version_string(attribute: &Attribute) -> Option<String> {
    let args = attribute.args_view()?;
    args.get("version").map(scalar_text_or_debug)
}

/// What a `::meta(...)` states: the map of its fields. `::meta()` states none, and is an empty map
/// rather than nothing. `None` when the attribute is not written as entries
/// ([`check_attributes`](crate::check_attributes) says so).
pub fn meta(attribute: &Attribute) -> Option<Value> {
    attribute.entries().ok().map(|entries| {
        Value::Tuple(
            Tuple::try_from_bindings(
                entries
                    .into_iter()
                    .map(|(k, m)| (tomet_ast::EntryKey::Name(k), m)),
            )
            .expect("Attribute::entries keys are distinct"),
        )
    })
}

/// The macros a `::macro` defines, in the order written: each entry is a name and its template.
///
/// A template is a [`Value`]: a string is a text macro, and `[ ... ]` or `@element[...]` is a
/// block/element macro (see [`crate::Arity`]). An entry of any other kind is returned too, because
/// refusing it is `tomet check`'s business and not a reader's; whoever calls the macro finds out
/// it cannot.
/// `::macro(gh: "...")` defines one and `::macro(gh: "...", n: "...")` defines several (see
/// [`Attribute::entries`]).
pub fn macros(attribute: &Attribute) -> Vec<(String, Value)> {
    entries(attribute)
        .into_iter()
        .filter_map(|(k, m)| Some((k, m.into_value()?)))
        .collect()
}

/// The `(name, member)` entries of an attribute, as [`Attribute::entries`] reads them. Empty for
/// `::name()`, and for an attribute that is not written as entries.
pub(crate) fn entries(attribute: &Attribute) -> Vec<(String, tomet_ast::Member)> {
    attribute.entries().unwrap_or_default()
}

fn first<B>(doc: &Document<B>, kind: AttributeKind) -> Option<Attribute> {
    attributes(doc)
        .into_iter()
        .find(|found| found.kind == kind)
        .map(|found| found.attribute)
}

/// The profiles this document promises with its first `::profile(...)`, each once, in the order written. A name
/// that is not a profile is left out here and reported by [`check_attributes`](crate::check_attributes).
pub fn document_profiles<B>(doc: &Document<B>) -> Vec<Profile> {
    let Some(attribute) = first(doc, AttributeKind::Profile) else {
        return Vec::new();
    };
    let mut profiles = Vec::new();
    for name in profile_names(&attribute) {
        if let Some(profile) = Profile::from_name(&name)
            && !profiles.contains(&profile)
        {
            profiles.push(profile);
        }
    }
    profiles
}

/// The kind this document declares with its first `::kind(...)`.
pub fn document_kind<B>(doc: &Document<B>) -> Option<String> {
    kind_name(&first(doc, AttributeKind::Kind)?)
}

/// The version of the kind this document asks for with its first `::kind(...)`.
pub fn document_kind_version<B>(doc: &Document<B>) -> Option<tomet_type::Version> {
    kind_version(&first(doc, AttributeKind::Kind)?)
}

/// The identity this document declares with its first `::id(...)`.
pub fn document_id<B>(doc: &Document<B>) -> Option<String> {
    id_name(&first(doc, AttributeKind::Id)?)
}

/// The kind a blueprint document is for; `None` for a document that is not a blueprint.
pub fn document_blueprint<B>(doc: &Document<B>) -> Option<String> {
    blueprint_target(&first(doc, AttributeKind::Blueprint)?)
}

/// Whether this document is a blueprint: it says so itself with `::kind(blueprint)`, or it is the
/// header of one, `::blueprint(X)`. A document that only registers a blueprint file
/// (`::blueprint(x: @file(...))`) is not.
pub fn is_blueprint<B>(doc: &Document<B>) -> bool {
    document_kind(doc).as_deref() == Some("blueprint") || document_blueprint(doc).is_some()
}

/// The name of the dictionary a document is, from its `::dictionary(name)` header; `None` for a
/// document that is not one. A registration (`::dictionary(tomet: @file(...))`) does not make the
/// document that writes it a dictionary.
pub fn document_dictionary<B>(doc: &Document<B>) -> Option<String> {
    let header = attributes(doc)
        .into_iter()
        .find(|found| found.kind == AttributeKind::Dictionary && found.attribute.is_own_header())?;
    dictionary_name(&header.attribute)
}

/// The namespace of the vocabulary a document is, from its `::vocabulary(ns)` header; `None` for a
/// document that is not one. A registration (`::vocabulary(@file(...))`) does not make the
/// document that writes it a vocabulary.
pub fn document_vocabulary<B>(doc: &Document<B>) -> Option<String> {
    let header = attributes(doc)
        .into_iter()
        .find(|found| found.kind == AttributeKind::Vocabulary && found.attribute.is_own_header())?;
    vocabulary_namespace(&header.attribute)
}

/// The version of the vocabulary a document is, from its `::vocabulary(ns, version: "0.1.0")` header;
/// `None` when the document is not a vocabulary or does not declare a version.
pub fn document_vocabulary_version<B>(doc: &Document<B>) -> Option<tomet_type::Version> {
    let header = attributes(doc)
        .into_iter()
        .find(|found| found.kind == AttributeKind::Vocabulary && found.attribute.is_own_header())?;
    vocabulary_version(&header.attribute)
}

/// Every `@file(...)` entry from registration `::vocabulary(...)` attributes in the document,
/// in the order written.
pub fn document_vocabulary_entries<B>(doc: &Document<B>) -> Vec<Value> {
    attributes(doc)
        .into_iter()
        .filter(|found| found.kind == AttributeKind::Vocabulary && !found.attribute.is_own_header())
        .flat_map(|found| vocabulary_files(&found.attribute))
        .collect()
}

/// The language version this document declares, as written.
pub fn document_version<B>(doc: &Document<B>) -> Option<String> {
    version_string(&first(doc, AttributeKind::Version)?)
}

/// The fields of the document's first `::meta(...)`: a map, empty for `::meta()`. Only the first is
/// read: `::meta` is written once.
pub fn document_meta<B>(doc: &Document<B>) -> Option<Value> {
    meta(&first(doc, AttributeKind::Meta)?)
}

/// The `(name, member)` entries of every attribute of `kind` in the document, in the order first
/// written (`::field(created: ...)`, `::blueprint(writ: ...)`). An entry written twice is the later one.
/// Empty when the document does not write it.
pub fn document_entries<B>(
    doc: &Document<B>,
    kind: AttributeKind,
) -> Vec<(String, tomet_ast::Member)> {
    let mut merged = Vec::new();
    for found in attributes(doc).iter().filter(|found| found.kind == kind) {
        merge_entries(&mut merged, entries(&found.attribute));
    }
    merged
}

/// Adds `more` to `into`; a name already there takes the new member where it stands.
fn merge_entries(
    into: &mut Vec<(String, tomet_ast::Member)>,
    more: Vec<(String, tomet_ast::Member)>,
) {
    for (name, member) in more {
        match into.iter().position(|(have, _)| *have == name) {
            Some(at) => into[at].1 = member,
            None => into.push((name, member)),
        }
    }
}

/// Every macro the document defines, in the order written; a name defined twice appears twice,
/// and the later one is the one that stands.
pub fn document_macros<B>(doc: &Document<B>) -> Vec<(String, Value)> {
    attributes(doc)
        .iter()
        .filter(|found| found.kind == AttributeKind::Macro)
        .flat_map(|found| macros(&found.attribute))
        .collect()
}

/// Every variable the document declares that can be read, by name. A name declared twice is the later
/// attribute. An entry that is not an attribute is left out; `tomet check` says why.
pub fn document_vars<B>(doc: &Document<B>) -> Vec<(String, VarDecl)> {
    let mut vars: Vec<(String, VarDecl)> = Vec::new();
    let mut index: BTreeMap<String, usize> = BTreeMap::new();
    for found in attributes(doc)
        .iter()
        .filter(|found| found.kind == AttributeKind::Var)
    {
        for (name, decl) in read_var_decls(&found.attribute) {
            let Ok(decl) = decl else { continue };
            match index.get(&name) {
                Some(&i) => vars[i].1 = decl,
                None => {
                    index.insert(name.clone(), vars.len());
                    vars.push((name, decl));
                }
            }
        }
    }
    vars
}

/// The text of a string value.
fn text(value: &Value) -> Option<String> {
    value.as_str().map(String::from)
}

/// A version as written. A number the reader kept as written is its text; one it did not is the text
/// it prints as.
fn scalar_text_or_debug(value: &Value) -> String {
    match value.as_scalar().and_then(|s| s.text()) {
        Some(text) => text.into_owned(),
        None => format!("{value:?}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tomet_scalar::Scalar;

    fn parse(src: &str) -> Document {
        tomet_ast_parser::parse_document(src).expect("parses")
    }

    #[test]
    fn a_profile_declaration_names_the_subsets_the_document_promises() {
        assert_eq!(
            document_profiles(&parse("::profile(oneline, standalone)\n")),
            [Profile::Oneline, Profile::Standalone]
        );
        // One name is not a list, and the order is the order written.
        assert_eq!(
            document_profiles(&parse("::profile(standalone)\n")),
            [Profile::Standalone]
        );
        assert_eq!(
            document_profiles(&parse("::profile(standalone, oneline)\n")),
            [Profile::Standalone, Profile::Oneline]
        );
        // Each once; a name that is not a profile is not one.
        assert_eq!(
            document_profiles(&parse("::profile(oneline, oneline, pure)\n")),
            [Profile::Oneline]
        );
        assert_eq!(document_profiles(&parse("::kind(note)\n")), []);
        // Only the first declaration counts, and written as an element it is not one.
        assert_eq!(
            document_profiles(&parse("::profile(oneline)\n::profile(standalone)\n")),
            [Profile::Oneline]
        );
        assert_eq!(document_profiles(&parse("@profile(oneline)\n")), []);
    }

    #[test]
    fn the_names_of_a_profile_declaration_come_back_as_written() {
        let names = |src: &str| {
            let doc = parse(src);
            let found = attributes(&doc);
            profile_names(&found[0].attribute)
        };
        assert_eq!(names("::profile(oneline, pure)\n"), ["oneline", "pure"]);
        assert_eq!(names("::profile(7)\n"), ["7"]);
        assert!(names("::profile()\n").is_empty());
    }

    #[test]
    fn a_dictionary_is_named_by_its_declaration() {
        assert_eq!(
            document_dictionary(&parse("::dictionary(tomet)\n")).as_deref(),
            Some("tomet")
        );
        assert_eq!(
            document_dictionary(&parse("::dictionary(name: tomet)\n")).as_deref(),
            Some("tomet")
        );
        assert_eq!(document_dictionary(&parse("::kind(note)\n")), None);
        // A registration is not the document being a dictionary.
        assert_eq!(
            document_dictionary(&parse("::dictionary(tomet: @file(tomet.dict.tmt))\n")),
            None
        );
    }

    #[test]
    fn an_id_is_what_the_id_declaration_names_dots_and_all() {
        assert_eq!(
            document_id(&parse("::id(std.config)\n\n=[ T ]\n")).as_deref(),
            Some("std.config")
        );
        assert_eq!(
            document_id(&parse("::id(doc-kWBcIUUz)\n")).as_deref(),
            Some("doc-kWBcIUUz")
        );
        assert_eq!(document_id(&parse("::kind(x)\n")), None);
        // `::meta(id: ...)` is not an identity.
        assert_eq!(document_id(&parse("::meta(id: a)\n")), None);
    }

    #[test]
    fn a_kind_is_what_the_kind_declaration_names() {
        assert_eq!(
            document_kind(&parse("::kind(j.daily)\n\n=[ Daily ]\n")).as_deref(),
            Some("j.daily")
        );
        assert_eq!(
            document_kind(&parse("::kind(config, 2)\n")).as_deref(),
            Some("config")
        );
        assert_eq!(
            document_kind(&parse("::kind(kind: note)\n")).as_deref(),
            Some("note")
        );
        assert_eq!(document_kind(&parse("::meta(id: x)\n")), None);
        // written as an element it is not an attribute
        assert_eq!(document_kind(&parse("@kind(config)\n")), None);
    }

    #[test]
    fn a_blueprint_names_the_kind_it_is_for() {
        for src in [
            "::blueprint(daily-note)\n",
            "::kind(blueprint)\n::blueprint(daily-note)\n\n=[ Tasks ]\n",
            "::blueprint(target: daily-note)\n",
        ] {
            assert_eq!(
                document_blueprint(&parse(src)).as_deref(),
                Some("daily-note"),
                "{src:?}"
            );
        }
        assert_eq!(document_blueprint(&parse("::kind(note)\n")), None);
    }

    #[test]
    fn a_blueprint_says_so_by_its_kind_or_by_naming_what_it_is_for() {
        for src in [
            "::kind(blueprint)\n",
            "::blueprint(daily-note)\n",
            "::kind(blueprint)\n::blueprint(daily-note)\n",
        ] {
            assert!(is_blueprint(&parse(src)), "{src:?}");
        }
        for src in [
            "::kind(note)\n",
            "::meta(title: x)\n\n=[ A ]\n",
            "::blueprint(daily-note: @file(daily-note.blueprint.tmt))\n",
        ] {
            assert!(!is_blueprint(&parse(src)), "{src:?}");
        }
    }

    #[test]
    fn a_version_is_the_text_it_was_written_as() {
        for (src, want) in [
            ("::version(1.0)\n", "1.0"),
            ("::version(1.10)\n", "1.10"),
            ("::version(1.10.0)\n", "1.10.0"),
            ("::version(2)\n", "2"),
            ("::version(\"1.0\")\n", "1.0"),
            ("::version(version: 1.10)\n", "1.10"),
        ] {
            assert_eq!(
                document_version(&parse(src)).as_deref(),
                Some(want),
                "{src}"
            );
        }
        assert_eq!(document_version(&parse("::kind(a)\n")), None);
    }

    #[test]
    fn meta_is_the_fields_of_the_first_meta_declaration() {
        let value = document_meta(&parse("::meta(title: Hello)\n")).expect("meta");
        assert_eq!(
            value,
            Value::Tuple(Tuple::from_named([(
                "title".into(),
                Value::Scalar(Scalar::Text("Hello".into())),
            )]))
        );
        assert_eq!(document_meta(&parse("#[ Hello ]\n")), None);
        // `::meta()` states no field: an empty map, not nothing
        assert_eq!(
            document_meta(&parse("::meta()\n")),
            Some(Value::Tuple(Tuple::new()))
        );
        // a value without a name is not a field
        assert_eq!(document_meta(&parse("::meta(x)\n")), None);
    }

    #[test]
    fn macros_are_the_entries_of_every_macros_declaration() {
        let doc = parse(
            "::macro(gh: \"https://x/$(1)\", n: 3, wiki: \"w/$(1)\", blk: [ hello ], el: @comment[ $(1) ])\n",
        );
        let read = document_macros(&doc);
        let names: Vec<&str> = read.iter().map(|(name, _)| name.as_str()).collect();
        // A template of any kind is read; refusing a kind is `check`'s.
        assert_eq!(names, ["gh", "n", "wiki", "blk", "el"]);
        assert_eq!(
            read[0].1,
            Value::Scalar(Scalar::Text("https://x/$(1)".to_string()))
        );
        assert_eq!(read[1].1, Value::Scalar(Scalar::Int(3)));
        assert!(matches!(read[3].1, Value::Blocks(_)));
        assert!(matches!(read[4].1, Value::Element(_)));
        // no entries, no macros
        assert!(document_macros(&parse("::macro()\n")).is_empty());
    }

    #[test]
    fn a_variable_declared_twice_is_the_later_declaration() {
        let doc = parse("::var(a: (default: 1))\n::var(a: (default: 2), b: ())\n");
        let vars = document_vars(&doc);
        assert_eq!(vars.len(), 2);
        assert_eq!(vars[0].0, "a");
        assert_eq!(vars[0].1.default, Some(Value::Scalar(Scalar::Int(2))));
        assert_eq!(vars[1].0, "b");
    }

    #[test]
    fn kind_version_reads_the_version_slot_of_kind() {
        let v = |s: &str| tomet_type::Version::parse(s).unwrap();
        assert_eq!(
            document_kind_version(&parse("::kind(writ, 0.1.0)\n")),
            Some(v("0.1.0"))
        );
        assert_eq!(
            document_kind_version(&parse("::kind(writ, \"0.1.0\")\n")),
            Some(v("0.1.0"))
        );
        assert_eq!(
            document_kind_version(&parse("::kind(writ, version: \"0.2.0\")\n")),
            Some(v("0.2.0"))
        );
        assert_eq!(document_kind_version(&parse("::kind(writ)\n")), None);
        assert_eq!(document_kind_version(&parse("::kind(writ, abc)\n")), None);
    }

    #[test]
    fn vocabulary_version_and_registration_entries() {
        let v = |s: &str| tomet_type::Version::parse(s).unwrap();
        let header_doc = parse("::vocabulary(deck, version: \"0.1.0\")\n");
        assert_eq!(document_vocabulary(&header_doc).as_deref(), Some("deck"));
        assert_eq!(document_vocabulary_version(&header_doc), Some(v("0.1.0")));
        assert!(document_vocabulary_entries(&header_doc).is_empty());

        let unversioned_header = parse("::vocabulary(deck)\n");
        assert_eq!(
            document_vocabulary(&unversioned_header).as_deref(),
            Some("deck")
        );
        assert_eq!(document_vocabulary_version(&unversioned_header), None);

        let reg_doc = parse(
            "::vocabulary(@file(writ@0.1.0.vocabulary.tmt), @file(writ@0.2.0.vocabulary.tmt))\n\
             ::vocabulary(@file(deck@0.1.0.vocabulary.tmt))\n",
        );
        assert_eq!(document_vocabulary(&reg_doc), None);
        assert_eq!(document_vocabulary_version(&reg_doc), None);
        let entries = document_vocabulary_entries(&reg_doc);
        assert_eq!(entries.len(), 3);
        assert!(entries.iter().all(|e| matches!(e, Value::Element(_))));
    }
}
