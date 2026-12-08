use std::collections::HashMap;
use tomet_ast::{Document, Value};
use tomet_tree::ValueExt;

use tomet_attribute::{AttributeKind, VarDecl};

/// What a document declares about itself that is not formatting or a registry: where it is exported
/// (`::export`), and the macros and variables it defines (`::macro`, `::var`).
///
/// A format in `::export` is a name, kept as written. What a name means, and how a document is
/// written in it, is not the language's: `tomet-convert` reads these.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct DocumentConfig {
    /// The format names of `::export`'s `type`, in the order written, each once.
    pub export_type: Vec<String>,
    /// Default output path specified by `::export`'s `path` as a plain string.
    pub export_path: Option<String>,
    /// Per-format output paths specified by `::export`'s `path` as a map of format name to path.
    pub export_paths: HashMap<String, String>,
    /// User-defined macro templates, from the `::macro` declaration.
    pub macros: HashMap<String, Value>,
    /// The variables declared with `::var`, in the order written. A later
    /// declaration of a name replaces an earlier one.
    pub vars: Vec<(String, VarDecl)>,
}

impl DocumentConfig {
    /// Returns the output path declared for the format `name`, falling back to
    /// [`export_path`](Self::export_path).
    pub fn export_path_for(&self, name: &str) -> Option<&str> {
        if let Some(path) = self.export_paths.get(name) {
            return Some(path.as_str());
        }
        self.export_path.as_deref()
    }
}

/// Returns this document's `::export`, `::macro` and `::var`.
///
/// `::export` is read in either form, `(type: commonmark, path: "README.md")` or the same keys in
/// `{...}`; a `path` is one path for every type, or a map of format to path.
pub fn document_config<B>(doc: &Document<B>) -> DocumentConfig {
    let mut config = DocumentConfig::default();

    for (key, member) in tomet_attribute::document_entries(doc, AttributeKind::Export) {
        match (key.as_str(), member) {
            ("type", tomet_ast::Member::Value(value)) => process_export_type(&value, &mut config),
            ("path", tomet_ast::Member::Value(value)) => process_export_path(&value, &mut config),
            ("path", tomet_ast::Member::Scope(scope)) => {
                for (fk, fv) in scope.bindings().named_values() {
                    if let Some(path_str) = clean_path_value(fv) {
                        config.export_paths.insert(fk.to_string(), path_str);
                    }
                }
            }
            _ => {}
        }
    }
    config.macros = tomet_attribute::document_macros(doc).into_iter().collect();
    config.vars = tomet_attribute::document_vars(doc);

    // Deduplicate export_type list while preserving order
    let mut seen = std::collections::HashSet::new();
    config.export_type.retain(|item| seen.insert(item.clone()));

    config
}

fn process_export_type(v: &Value, config: &mut DocumentConfig) {
    if let Some(s) = v.as_str() {
        config.export_type.push(s.trim().to_string());
    } else if let Value::Tuple(tuple) = v {
        for item in tuple.unnamed() {
            if let Some(s) = item.as_str() {
                config.export_type.push(s.trim().to_string());
            }
        }
    }
}

fn process_export_path(v: &Value, config: &mut DocumentConfig) {
    match v {
        // A map under `export.path` is always a format -> path table
        // (e.g. `{ commonmark: "README.md", html: "index.html" }") -- an
        // export destination is always just a filesystem path, never a
        // "kind of reference" needing a `file:`/`path:`-style key wrapper.
        Value::Tuple(tuple) if !tuple.has_no_bindings() => {
            for (fk, fv) in tuple.bindings().named_values() {
                if let Some(path_str) = clean_path_value(fv) {
                    config.export_paths.insert(fk.to_string(), path_str);
                }
            }
        }
        _ => {
            if let Some(path_str) = clean_path_value(v) {
                config.export_path = Some(path_str);
            }
        }
    }
}

/// Trims a plain path string. Non-string values (and the retired
/// `file(...)`/`path(...)`/`{ file: ... }` wrapper forms) aren't
/// meaningful here and return `None`.
fn clean_path_value(v: &Value) -> Option<String> {
    v.as_str().map(|s| s.trim().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use tomet_ast_parser::parse_document;

    #[test]
    fn parses_the_export_declaration_args() {
        let doc =
            parse_document("::export(\n  type: commonmark\n  path: \"README.md\"\n)\n").unwrap();

        let config = document_config(&doc);
        assert_eq!(config.export_type, vec!["commonmark".to_string()]);
        assert_eq!(config.export_path.as_deref(), Some("README.md"));
        assert_eq!(config.export_path_for("commonmark"), Some("README.md"));
    }

    #[test]
    fn parses_the_export_declaration_data_with_sequence_and_map_paths() {
        let doc = parse_document(
            "::export(\n  type: (commonmark, html)\n  path: (\n    commonmark: \"README.md\"\n    html: \"index.html\"\n  )\n)\n",
        )
        .unwrap();

        let config = document_config(&doc);
        assert_eq!(
            config.export_type,
            vec!["commonmark".to_string(), "html".to_string()]
        );
        assert_eq!(config.export_path_for("commonmark"), Some("README.md"));
        assert_eq!(config.export_path_for("html"), Some("index.html"));
    }

    #[test]
    fn handles_no_declarations() {
        let doc = parse_document("#[ Hello ]\n").unwrap();
        let config = document_config(&doc);
        assert_eq!(config, DocumentConfig::default());
    }

    #[test]
    fn parses_the_macros_declaration() {
        let doc = parse_document("::macro(\n  gh: \"https://github.com/org/repo/issues/$1\"\n  jira: \"https://jira.org/browse/$1\"\n)\n").unwrap();
        let config = document_config(&doc);
        assert_eq!(
            config.macros.get("gh").and_then(|v| v.as_str()),
            Some("https://github.com/org/repo/issues/$1")
        );
        assert_eq!(
            config.macros.get("jira").and_then(|v| v.as_str()),
            Some("https://jira.org/browse/$1")
        );
    }

    #[test]
    fn the_macros_declaration_reads_every_entry() {
        let doc = parse_document("::macro(\n  a: \"1\"\n  b: \"2\"\n)\n").unwrap();
        let config = document_config(&doc);
        assert_eq!(config.macros.len(), 2);
    }
}
