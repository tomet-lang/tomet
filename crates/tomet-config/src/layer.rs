//! One config file's contribution to a stacked [`Config`](crate::Config).
//!
//! A vault's configuration is a stack of files -- the vault's file (`vault.ctmt`), then the entry
//! document of each Folder on the way down to a document, then the document's own declarations --
//! and the nearer layer wins, key by key. Each layer holds only what a file of its kind may declare
//! ([`ConfigLayer::restrict_to`]). Each concern is a declaration of its own (`::format`, `::field`, `::workspace`,
//! `::cache`, `::blueprint`, `::vocabulary`, `::dictionary`, `::macro`, `::var`), and a layer keeps what
//! each one said.
//! They are of three kinds, and the kind decides how they are read: tables from a name to a
//! definition (`::macro`, `::var`, `::field`, `::blueprint`,
//! `::dictionary`: merged by name), file lists (`::vocabulary`: stacked in registration order),
//! knobs of a tool (`::format`, `::workspace`, `::cache`, `::export`:
//! merged key by key), and pointers to other files (`::import`, not implemented yet).
//! Merging happens on those values, before they become a [`Config`](crate::Config): a typed group
//! cannot tell a key that was never written from one written with its default, so two typed groups
//! cannot be merged without guessing.

use std::collections::HashMap;

use tomet_ast::{Document, Element, Member, Tuple, Value};
use tomet_attribute::{
    AttributeKind, Host, REGISTRATION, VarDecl, attributes, document_entries,
    document_vocabulary_entries,
};
use tomet_scalar::Scalar;
use tomet_tree::ValueExt;

fn member_to_value(member: Member) -> Value {
    match member {
        Member::Value(v) => v,
        Member::Scope(scope) => {
            let pairs = scope.into_entries().filter_map(|(k, m)| {
                let name = k.as_name()?.to_string();
                Some((name, member_to_value(m)))
            });
            Value::Tuple(Tuple::from_named(pairs))
        }
    }
}

fn all_entries<B>(doc: &Document<B>, kind: AttributeKind) -> Vec<(String, Value)> {
    attributes(doc)
        .into_iter()
        .filter(|found| found.kind == kind)
        .filter_map(|found| found.attribute.entries().ok())
        .flatten()
        .map(|(k, m)| (k, member_to_value(m)))
        .collect()
}

fn doc_value_entries<B>(doc: &Document<B>, kind: AttributeKind) -> Vec<(String, Value)> {
    document_entries(doc, kind)
        .into_iter()
        .map(|(k, m)| (k, member_to_value(m)))
        .collect()
}

/// The settings, name tables, macros and variables one file declares, ready to be stacked.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ConfigLayer {
    format: Vec<(String, Value)>,
    fields: Vec<(String, Value)>,
    workspace: Vec<(String, Value)>,
    cache: Vec<(String, Value)>,
    blueprints: Vec<(String, Value)>,
    vocabularies: Vec<Value>,
    dictionaries: Vec<(String, Value)>,
    macros: HashMap<String, Value>,
    vars: Vec<(String, VarDecl)>,
}

impl ConfigLayer {
    /// What `doc` declares.
    pub fn from_doc<B>(doc: &Document<B>) -> Self {
        Self {
            format: all_entries(doc, AttributeKind::Format),
            fields: all_entries(doc, AttributeKind::Field),
            workspace: all_entries(doc, AttributeKind::Workspace),
            cache: all_entries(doc, AttributeKind::Cache),
            blueprints: doc_value_entries(doc, AttributeKind::Blueprint),
            vocabularies: document_vocabulary_entries(doc),
            dictionaries: doc_value_entries(doc, AttributeKind::Dictionary),
            macros: tomet_attribute::document_macros(doc).into_iter().collect(),
            vars: tomet_attribute::document_vars(doc),
        }
    }

    /// The entries this layer holds for the map-like declaration `kind`; `None` for a declaration
    /// that is not a map-like setting of the vault.
    fn entries_mut(&mut self, kind: AttributeKind) -> Option<&mut Vec<(String, Value)>> {
        match kind {
            AttributeKind::Format => Some(&mut self.format),
            AttributeKind::Field => Some(&mut self.fields),
            AttributeKind::Workspace => Some(&mut self.workspace),
            AttributeKind::Cache => Some(&mut self.cache),
            AttributeKind::Blueprint => Some(&mut self.blueprints),
            AttributeKind::Dictionary => Some(&mut self.dictionaries),
            _ => None,
        }
    }

    /// Keeps only what a file of `host` may declare: a document or a Folder's entry
    /// ([`Host::Tmt`]) does not set what governs the whole vault or register the vault's files, and
    /// a `.ctmt` ([`Host::Ctmt`]) declares no `::field` either. `tomet check` reports what is
    /// dropped here; the loader only obeys the scope.
    pub fn restrict_to(&mut self, host: Host) {
        // What a layer holds of an attribute with a header of its own is its registrations, whose
        // scope is `REGISTRATION`, below; the header itself is not a setting.
        let settings = AttributeKind::ALL
            .into_iter()
            .filter(|k| !k.spec().own_header && !k.allowed_in(host));
        for kind in settings {
            if let Some(entries) = self.entries_mut(kind) {
                entries.clear();
            }
            match kind {
                AttributeKind::Macro => self.macros.clear(),
                AttributeKind::Var => self.vars.clear(),
                _ => {}
            }
        }
        if !REGISTRATION.allows(host) {
            self.blueprints.clear();
            self.vocabularies.clear();
            self.dictionaries.clear();
        }
    }

    /// Lays `inner` over `self`: the inner layer wins where both say something.
    ///
    /// Entries are kept in order and merged key by key when the [`Config`](crate::Config)
    /// is read (a tuple with named entries merges; any other tuple or a scalar is replaced); a name table, the macros and the
    /// variables are replaced by name.
    pub(crate) fn push_inner(&mut self, inner: &ConfigLayer) {
        self.format.extend(inner.format.iter().cloned());
        self.fields.extend(inner.fields.iter().cloned());
        self.workspace.extend(inner.workspace.iter().cloned());
        self.cache.extend(inner.cache.iter().cloned());
        self.blueprints.extend(inner.blueprints.iter().cloned());
        self.vocabularies.extend(inner.vocabularies.iter().cloned());
        self.dictionaries.extend(inner.dictionaries.iter().cloned());
        self.macros.extend(inner.macros.clone());
        for (name, decl) in &inner.vars {
            match self.vars.iter_mut().find(|(held, _)| held == name) {
                Some(slot) => slot.1 = decl.clone(),
                None => self.vars.push((name.clone(), decl.clone())),
            }
        }
    }

    pub(crate) fn format(&self) -> &[(String, Value)] {
        &self.format
    }

    pub(crate) fn fields(&self) -> &[(String, Value)] {
        &self.fields
    }

    pub(crate) fn workspace(&self) -> &[(String, Value)] {
        &self.workspace
    }

    pub(crate) fn cache(&self) -> &[(String, Value)] {
        &self.cache
    }

    pub(crate) fn macros(&self) -> &HashMap<String, Value> {
        &self.macros
    }

    pub(crate) fn vars(&self) -> &[(String, VarDecl)] {
        &self.vars
    }

    /// The registered blueprint files, in the order registered; a name registered twice is the
    /// later one.
    pub(crate) fn blueprint_paths(&self) -> Vec<String> {
        registered_paths(&self.blueprints)
    }

    /// The registered vocabulary files, in the order registered; a path registered twice is kept
    /// once, in registration order.
    pub(crate) fn vocabulary_paths(&self) -> Vec<String> {
        let mut paths = Vec::new();
        for value in &self.vocabularies {
            if let Some(path) = registered_path(value)
                && !paths.contains(&path)
            {
                paths.push(path);
            }
        }
        paths
    }

    /// The registered dictionary files, in the order registered; a name registered twice is the
    /// later one.
    pub(crate) fn dictionary_paths(&self) -> Vec<String> {
        registered_paths(&self.dictionaries)
    }
}

/// The `(name, path)` pairs a document registers in its `::blueprint` or
/// `::dictionary` (`kind`), in the order written: `::blueprint(writ: @file(path))`. An entry that is not a reference to a file is left out.
pub fn registry_entries<B>(doc: &Document<B>, kind: AttributeKind) -> Vec<(String, String)> {
    document_entries(doc, kind)
        .into_iter()
        .filter_map(|(name, member)| {
            member
                .as_value()
                .and_then(registered_path)
                .map(|path| (name, path))
        })
        .collect()
}

/// The `(name, path)` pairs one keyed registry declaration (`::blueprint` or `::dictionary`) registers; see [`registry_entries`].
pub fn registered_by(declaration: &tomet_attribute::Attribute) -> Vec<(String, String)> {
    declaration
        .entries()
        .unwrap_or_default()
        .into_iter()
        .filter_map(|(name, member)| {
            member
                .as_value()
                .and_then(registered_path)
                .map(|path| (name, path))
        })
        .collect()
}

/// The paths of a name table of `name: @file(path)`, a later entry for a name replacing the earlier
/// one in place. An entry that is not a reference to a file registers nothing.
fn registered_paths(table: &[(String, Value)]) -> Vec<String> {
    let mut named: Vec<(&str, Option<String>)> = Vec::new();
    for (name, value) in table {
        let path = registered_path(value);
        match named.iter_mut().find(|(held, _)| *held == name) {
            Some(slot) => slot.1 = path,
            None => named.push((name, path)),
        }
    }
    named.into_iter().filter_map(|(_, path)| path).collect()
}

/// The path an entry of a registry names: `@file(path)`, or the path as a plain string.
fn registered_path(value: &Value) -> Option<String> {
    match value {
        Value::Element(el) => file_target(el),
        Value::Scalar(Scalar::Text(path)) => Some(path.clone()),
        _ => None,
    }
}

fn file_target(el: &Element) -> Option<String> {
    if !el.name.is_bare_named("file") {
        return None;
    }
    let args = tomet_semantics::element_args_view(el.as_view())?;
    args.get("target")
        .and_then(|target| target.as_str())
        .map(str::to_string)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Config;

    fn layer(src: &str) -> ConfigLayer {
        ConfigLayer::from_doc(&tomet_ast_parser::parse_document(src).expect("parse"))
    }

    #[test]
    fn the_inner_layer_wins_key_by_key() {
        let outer = layer(
            "::format(element: (table: (max_col_width: 50), link: (no_space: true)), meta: (always_newline: true))\n::macro(a: \"outer-a\", b: \"outer-b\")\n",
        );
        let inner =
            layer("::format(element: (table: (max_col_width: 80)))\n::macro(b: \"inner-b\")\n");
        let cfg = Config::from_layers([&outer, &inner]);
        // Replaced where the inner layer says something ...
        assert_eq!(cfg.format.table_max_col_width, Some(80));
        // ... and kept where it does not, down to a sibling key of the same map.
        assert_eq!(
            cfg.format.link_target_colon,
            Some(tomet_style::ColonSpacing::Tight)
        );
        assert_eq!(
            cfg.meta.field_layout,
            Some(tomet_style::GroupLayout::OnePerLine)
        );
        assert_eq!(
            cfg.macros.get("a").and_then(|v| v.as_str()),
            Some("outer-a")
        );
        assert_eq!(
            cfg.macros.get("b").and_then(|v| v.as_str()),
            Some("inner-b")
        );
    }

    #[test]
    fn a_name_table_is_merged_by_name_and_the_later_entry_wins() {
        let outer = layer(
            "::blueprint(a: @file(a.tmt), b: @file(b.tmt))\n::field(created: (type: datetime))\n",
        );
        let inner = layer(
            "::blueprint(b: @file(b2.tmt), c: @file(c.tmt))\n::field(created: (format: rfc3339))\n",
        );
        let cfg = Config::from_layers([&outer, &inner]);
        assert_eq!(
            cfg.registry.blueprints,
            vec![
                "a.tmt".to_string(),
                "b2.tmt".to_string(),
                "c.tmt".to_string()
            ]
        );
        let created = cfg.meta.fields.get("created").expect("created");
        assert_eq!(created.field_type.as_deref(), Some("datetime"));
        assert_eq!(created.format.as_deref(), Some("rfc3339"));
    }

    #[test]
    fn a_registry_entry_that_is_not_a_file_registers_nothing() {
        let cfg = Config::from_layers([&layer("::vocabulary(@file(deck.tmt), 3, @link(x))\n")]);
        assert_eq!(cfg.registry.vocabularies, vec!["deck.tmt".to_string()]);
    }

    #[test]
    fn multiple_vocabularies_including_multiple_versions_are_preserved_in_order() {
        let outer = layer(
            "::vocabulary(@file(writ@0.1.0.vocabulary.tmt), @file(writ@0.2.0.vocabulary.tmt))\n",
        );
        let inner = layer(
            "::vocabulary(@file(writ@0.1.0.vocabulary.tmt), @file(deck@0.1.0.vocabulary.tmt))\n",
        );
        let cfg = Config::from_layers([&outer, &inner]);
        assert_eq!(
            cfg.registry.vocabularies,
            vec![
                "writ@0.1.0.vocabulary.tmt".to_string(),
                "writ@0.2.0.vocabulary.tmt".to_string(),
                "deck@0.1.0.vocabulary.tmt".to_string(),
            ]
        );
    }

    #[test]
    fn dictionaries_are_registered_and_stacked_by_name() {
        let outer = layer("::dictionary(tomet: @file(a.tmt), user: @file(u.tmt))\n");
        let inner = layer("::dictionary(tomet: @file(b.tmt))\n");
        let cfg = Config::from_layers([&outer, &inner]);
        assert_eq!(
            cfg.registry.dictionaries,
            vec!["b.tmt".to_string(), "u.tmt".to_string()]
        );
        assert!(cfg.registry.vocabularies.is_empty());
    }

    #[test]
    fn each_layer_keeps_what_its_kind_of_file_may_declare() {
        let src = "::blueprint(b: @file(b.tmt))\n::vocabulary(@file(v.tmt))\n\
                   ::dictionary(d: @file(d.tmt))\n::field(author: (type: string))\n\
                   ::macro(m: \"x\")\n";

        let mut vault = layer(src);
        vault.restrict_to(Host::Vault);
        let cfg = Config::from_layers([&vault]);
        assert_eq!(cfg.registry.blueprints, vec!["b.tmt".to_string()]);
        assert_eq!(cfg.registry.vocabularies, vec!["v.tmt".to_string()]);
        assert_eq!(cfg.registry.dictionaries, vec!["d.tmt".to_string()]);
        assert!(cfg.meta.fields.contains_key("author"));
        assert!(cfg.macros.contains_key("m"));

        // A document registers nothing: the vault's files are the vault's to name.
        let mut document = layer(src);
        document.restrict_to(Host::Tmt);
        let cfg = Config::from_layers([&document]);
        assert_eq!(cfg.registry, crate::RegistryConfig::default());
        assert!(cfg.meta.fields.contains_key("author"));
        assert!(cfg.macros.contains_key("m"));

        // Other data declares no `::field` either: fields are what documents carry.
        let mut data = layer(src);
        data.restrict_to(Host::Ctmt);
        let cfg = Config::from_layers([&data]);
        assert_eq!(cfg.registry, crate::RegistryConfig::default());
        assert!(cfg.meta.fields.is_empty());
        assert!(cfg.macros.contains_key("m"));
    }

    #[test]
    fn the_workspace_is_dropped_from_a_layer_that_may_not_declare_it() {
        let mut l =
            layer("::workspace(ignore: (\"a\"))\n::format(element: (link: (no_space: true)))\n");
        l.restrict_to(Host::Tmt);
        let cfg = Config::from_layers([&l]);
        assert!(cfg.workspace.ignore.is_empty());
        assert_eq!(
            cfg.format.link_target_colon,
            Some(tomet_style::ColonSpacing::Tight),
            "the rest of the layer still applies"
        );
    }

    #[test]
    fn the_cache_is_dropped_from_a_layer_that_may_not_declare_it() {
        let mut l = layer(
            "::cache(dir: \".tomet/cache\", local: true)\n::format(element: (link: (no_space: true)))\n",
        );
        l.restrict_to(Host::Tmt);
        let cfg = Config::from_layers([&l]);
        assert_eq!(cfg.cache.dir, None);
        assert!(!cfg.cache.local);
        assert_eq!(
            cfg.format.link_target_colon,
            Some(tomet_style::ColonSpacing::Tight),
            "the rest of the layer still applies"
        );
    }
}
