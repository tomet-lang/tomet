//! What checking finds in one document: the one place `tomet check`,
//! `tomet stats` and the language server get it from.
//!
//! It is assembled here, once, so that no caller has to put the same four
//! steps together again -- or not to, and silently report less. A check
//! added here reaches all of them.

use std::path::Path;

use tomet_ast::Document;

use crate::{Unresolved, Vault};

/// What checking finds in one document that parsed: the validator's
/// diagnostics, and the `{$ ... }` that had no value.
///
/// It is what `check` reports and what `stats` counts, so the two agree
/// about which documents fail and how many warnings there are.
pub struct Findings {
    pub diagnostics: Vec<tomet_validator::Diagnostic>,
    pub unresolved: Vec<Unresolved>,
}

impl Findings {
    /// Whether checking fails this document.
    pub fn has_errors(&self) -> bool {
        self.diagnostics.iter().any(is_error)
    }

    /// How many warnings checking reports for this document.
    pub fn warnings(&self) -> usize {
        self.unresolved.len() + self.diagnostics.iter().filter(|d| !is_error(d)).count()
    }
}

/// A warning is the document telling you about itself -- `@draft`,
/// `@fixme`. It is reported and does not fail the run: marking a gap has
/// to stay cheaper than leaving it unmarked.
pub fn is_error(d: &tomet_validator::Diagnostic) -> bool {
    d.severity() == tomet_validator::Severity::Error
}

impl Vault {
    /// What checking finds in `doc`, which was read from `path` in this vault.
    ///
    /// The document is validated as written, against the vocabularies it has
    /// in scope, the blueprint its `::kind` names (if the vault declares one),
    /// and the `type:` the settings declare for its `::meta` fields, and no
    /// setting that only the vault config may make is written anywhere but there. Then a
    /// copy of it is prepared, to report what could not be resolved; `doc`
    /// itself is not changed, so the spans in the findings are the ones in the
    /// text the caller has.
    pub fn findings(&self, path: &Path, doc: &Document) -> Findings {
        // The blueprint for the document's kind, if the vault declares one:
        // the one part of the check that needs the disk.
        let blueprint = tomet_attribute::document_kind(doc)
            .filter(|kind| kind != "blueprint")
            .and_then(|kind| {
                tomet_workspace::blueprint::find_blueprint(&self.root, &kind, &self.config)
            })
            .and_then(|path| std::fs::read_to_string(path).ok())
            .and_then(|src| tomet_ast_parser::parse_document(&src).ok());
        let mut diagnostics = self.diagnostics(doc, blueprint.as_slice());

        // What only the vault config may set has no effect anywhere else. This
        // is the one check that needs the path: the validator cannot tell a
        // vault config from any other document by what is in it.
        if !may_set_vault_only(path, doc, self.config.workspace.folder_entry()) {
            tomet_validator::check_vault_only_attributes(doc, &mut diagnostics);
        }

        // The vault config names the Folder entry file, and what it names must be a file name.
        if path.file_name().and_then(|name| name.to_str())
            == Some(tomet_load_config::VAULT_CONFIG_FILE)
        {
            diagnostics.extend(folder_entry_problem(doc));
        }

        diagnostics.extend(self.registry_name_mismatches(doc));

        // A `{$ ... }` with no value is not an error: a document showing one
        // as an example is a legitimate document, and `export` leaves it
        // in the output as written. Saying so here is what tells that
        // apart from a typo, which otherwise renders as itself and is
        // never mentioned by anything.
        //
        // Run on a copy: this reports on the document as written, and
        // `prepare` rewrites the tree.
        let mut prepared = doc.clone();
        let mut unresolved = self.prepare(&mut prepared, path).unresolved;
        // A blueprint is written to be filled in: a variable with no default has
        // no value until the document is created from it, and that is not a
        // mistake there.
        if tomet_attribute::document_kind(doc).as_deref() == Some("blueprint") {
            unresolved.retain(|u| !u.awaits_input);
        }

        // Cache lookup and entry validation failures (undeclared `::cache`,
        // disallowed `local: true`, cache miss, unreadable/corrupt `.cache.ctmt`)
        // are errors in `tomet check`, not warnings.
        let mut kept_unresolved = Vec::with_capacity(unresolved.len());
        for item in unresolved {
            if item.cache_error {
                diagnostics.push(tomet_validator::Diagnostic::CacheError {
                    reason: item.reason,
                    span: item.span,
                });
            } else {
                kept_unresolved.push(item);
            }
        }

        Findings {
            diagnostics,
            unresolved: kept_unresolved,
        }
    }
}

/// Whether `doc`, read from `path`, may write what only the vault config sets.
///
/// The vault config may. So may a config document that is not a layer of any
/// stack -- a sample or a template under another name -- because nothing reads it,
/// so there is nothing for the setting to fail to affect. A Folder's entry file
/// (named `entry`, see [`tomet_config::WorkspaceConfig::folder_entry`]) and an
/// ordinary document are the layers it would be wrongly written in.
fn may_set_vault_only(path: &Path, doc: &Document, entry: &str) -> bool {
    let name = path.file_name().and_then(|name| name.to_str());
    if name == Some(tomet_load_config::VAULT_CONFIG_FILE) {
        return true;
    }
    name != Some(entry) && tomet_attribute::document_kind(doc).as_deref() == Some("config")
}

/// The report on `workspace.folder.entry` in the vault config `doc`, when it is not a bare file
/// name. Read off `doc` itself, not the vault's loaded config: the text may be an unsaved edit.
fn folder_entry_problem(doc: &Document) -> Option<tomet_validator::Diagnostic> {
    let reason = tomet_config::Config::from_doc(doc)
        .workspace
        .folder_entry_problem()?;
    let span = tomet_attribute::attributes(doc)
        .into_iter()
        .find(|found| found.kind == tomet_attribute::AttributeKind::Workspace)?
        .span;
    Some(tomet_validator::Diagnostic::InvalidDefinition {
        attribute: "workspace",
        name: "folder.entry".to_string(),
        reason: reason.to_string(),
        span,
    })
}

impl Vault {
    /// The entries of `doc`'s `::blueprint` and `::dictionary` whose key is not the name the
    /// registered file gives itself. A file that cannot be read or parsed is not reported here: the
    /// vault reports that once, where it loads it.
    fn registry_name_mismatches(&self, doc: &Document) -> Vec<tomet_validator::Diagnostic> {
        use tomet_attribute::AttributeKind;

        let mut out = Vec::new();
        for found in tomet_attribute::attributes(doc) {
            let declaration = match found.kind {
                AttributeKind::Blueprint => "blueprint",
                AttributeKind::Dictionary => "dictionary",
                _ => continue,
            };
            for (name, path) in tomet_config::registered_by(&found.attribute) {
                let full_path = self.root.join(&path);
                let Some(src) = std::fs::read_to_string(&full_path).ok() else {
                    continue;
                };
                let declared = if found.kind == AttributeKind::Blueprint
                    && full_path.extension().and_then(|ext| ext.to_str()) == Some("ctmt")
                {
                    tomet_ast_parser::parse_data_document(&src)
                        .ok()
                        .and_then(|registered| tomet_attribute::document_blueprint(&registered))
                } else {
                    let Some(registered) = tomet_ast_parser::parse_document(&src).ok() else {
                        continue;
                    };
                    match found.kind {
                        AttributeKind::Blueprint => {
                            tomet_attribute::document_blueprint(&registered)
                        }
                        AttributeKind::Dictionary => {
                            tomet_attribute::document_dictionary(&registered)
                        }
                        _ => None,
                    }
                };
                if declared.as_deref() != Some(name.as_str()) {
                    out.push(tomet_validator::Diagnostic::RegistryNameMismatch {
                        attribute: declaration,
                        name,
                        declared,
                        span: found.span,
                    });
                }
            }
        }
        out
    }
}
