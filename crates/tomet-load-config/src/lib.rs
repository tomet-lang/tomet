//! =[ tomet-load-config ]
//!
//! Finds the config that governs a path, by walking up from it, and
//! reads it. `tomet-config` owns the `Config` type and its pure parsing
//! (`load_config_from_str`); this crate is the filesystem half, split
//! out so `tomet-config` itself can stay layer 3 and disk-free.
//!
//! Shares the `tomet-load` name prefix deliberately: both crates are
//! "read something correctly off disk," one a document, one a config.
//! `tomet-load`'s own `Vault::discover` calls [`find_vault`]
//! directly rather than duplicating the walk.
//!
//! =[ The layers ]
//!
//! Configuration is a stack of files, outermost first:
//!
//! - (vault) [`VAULT_FILE`], `vault.ctmt`: the vault boundary -- a vault is the directory holding
//!   it -- and what the vault declares: what governs the whole vault (`::workspace`, `::cache`),
//!   the files it is read with (`::blueprint`, `::vocabulary`, `::dictionary`), and the settings
//!   every document of it starts from (`::format`, `::field`, `::macro`, `::var`).
//! - (folder) the Folder's entry file, in each directory from the vault root down to the
//!   document, the root's included: its leading `::` declarations apply to its folder and below.
//!   The entry file is an ordinary document that is also a layer; its name is the vault's to choose
//!   ([`WorkspaceConfig::folder_entry`](tomet_config::WorkspaceConfig::folder_entry),
//!   `::workspace(folder: ( entry: ... ))`) and is not a constant of this crate.
//! - (document) the document's own declarations (`::format`, `::field`, `::macro`, ...), applied
//!   by [`config_for`].
//!
//! The nearer layer wins, key by key; see [`Config::from_layers`] for the
//! merge. The nearest [`VAULT_FILE`] ends the walk, so an outer vault never leaks into an inner
//! one. Each layer holds what a file of its kind may declare ([`ConfigLayer::restrict_to`]): what
//! only `vault.ctmt` may write has no effect in a folder or a document layer, and `tomet check`
//! reports it.
//!
//! The walk is not circular because the vault comes first: the vault's file is found by its fixed
//! name, it alone names the entry file, and only then are the folder layers read. Since no other
//! layer may set the name, one name holds for the whole walk.
//!
//! =[ A `.ctmt` is not under the stack ]
//!
//! A `.ctmt` other than the vault's is decided by its own declarations alone ([`config_for_data`]).
//! It is standalone data that other applications read without knowing the vault, so the same file
//! must read and print the same wherever it sits. The vault's settings are for its documents.
//!
//! =[ Why the vault's file is data ]
//!
//! What the vault's file says is settings, and settings are data: it has no prose to read, so it
//! is cotomet and not a `.tmt` document. The body that used to sit in it is the root Folder's
//! entry document, as for any Folder. Its body below the declarations is left empty.
//!
//! Every user of [`VAULT_FILE`], in code and in tests, refers to the constant here rather
//! than spelling it.
//!
//! Why these names. `vault`, and not `repo`, `root`, `global` or `default`: a vault can be a
//! subdirectory of a repository (`repo` would lie), `root` collides with `root:` keys, `global`
//! reads as a per-user layer, and `default` claims the bottom of the stack although it sits above
//! the built-in defaults. The file is the marker, so no `root: true` key is needed. The extension
//! says it is data, so the name needs no `config`. The vault's file keeps its own fixed name
//! because it has to be found before anything can be read from it; a Folder's entry file is a
//! document of the Folder itself, so its name is a vault setting, with `self.tmt` as the
//! default.

use std::path::{Path, PathBuf};

use tomet_attribute::Host;
use tomet_config::{Config, ConfigError, ConfigLayer};

/// The vault's file: the file whose directory is the vault.
pub const VAULT_FILE: &str = "vault.ctmt";

/// The layers governing a path, outermost first, with where the vault is.
struct Stack {
    layers: Vec<ConfigLayer>,
    vault_file: PathBuf,
    vault_root: PathBuf,
}

/// Whether `path` is a vault's file, by its name: the name is what makes it one.
pub fn is_vault_file(path: &Path) -> bool {
    path.file_name().and_then(|name| name.to_str()) == Some(VAULT_FILE)
}

/// Reads the vault's file as the outermost layer. A file that cannot be read or parsed contributes
/// nothing: it is still where it is, so it still marks the vault.
fn read_vault_layer(path: &Path) -> ConfigLayer {
    let mut layer = std::fs::read_to_string(path)
        .ok()
        .and_then(|src| tomet_ast_parser::parse_data_document(&src).ok())
        .map(|doc| ConfigLayer::from_doc(&doc))
        .unwrap_or_default();
    layer.restrict_to(Host::Vault);
    layer
}

/// A folder layer, a Folder's entry document: what a document may declare.
fn read_folder_layer(path: &Path) -> ConfigLayer {
    let mut layer = std::fs::read_to_string(path)
        .ok()
        .and_then(|src| tomet_ast_parser::parse_document(&src).ok())
        .map(|doc| ConfigLayer::from_doc(&doc))
        .unwrap_or_default();
    layer.restrict_to(Host::Tmt);
    layer
}

fn find_stack(start: &Path) -> Option<Stack> {
    let mut current = if start.is_file() {
        start.parent()?.to_path_buf()
    } else {
        start.to_path_buf()
    };
    // The directories from `start` up to the vault root, nearest first.
    let mut dirs = Vec::new();
    loop {
        dirs.push(current.clone());
        if current.join(VAULT_FILE).is_file() {
            break;
        }
        if !current.pop() {
            return None;
        }
    }

    let vault_root = dirs.last()?.clone();
    let vault_file = vault_root.join(VAULT_FILE);
    // Only the vault's file names the entry file, so it is read before any folder layer.
    let vault_layer = read_vault_layer(&vault_file);
    let entry = Config::from_layers([&vault_layer])
        .workspace
        .folder_entry()
        .to_string();
    let mut layers = vec![vault_layer];
    for dir in dirs.iter().rev() {
        let folder = dir.join(&entry);
        if folder.is_file() {
            layers.push(read_folder_layer(&folder));
        }
    }
    let vault_root = if vault_root.as_os_str().is_empty() {
        PathBuf::from(".")
    } else {
        vault_root
    };
    Some(Stack {
        layers,
        vault_file,
        vault_root,
    })
}

/// The vault governing `start` and its stacked config: searches `start` and its
/// parent directories for the nearest [`VAULT_FILE`].
///
/// Returns `(Config, vault_file_path, vault_directory_path)`. The `Config` is
/// the vault's file with every Folder entry file between the vault root and
/// `start` laid over it; the document's own declarations are not part of it (that
/// is [`config_for`]'s).
pub fn find_vault(start: &Path) -> Option<(Config, PathBuf, PathBuf)> {
    let stack = find_stack(start)?;
    let config = Config::from_layers(&stack.layers);
    Some((config, stack.vault_file, stack.vault_root))
}

/// Reads a vault's file on its own, with no layer over it.
pub fn load_config_from_file(path: &Path) -> Result<Config, ConfigError> {
    let src = std::fs::read_to_string(path).map_err(|source| ConfigError::Io {
        path: path.to_path_buf(),
        source,
    })?;
    tomet_config::load_config_from_str(&src).map_err(|error| match error {
        ConfigError::Parse { path: None, source } => ConfigError::Parse {
            path: Some(path.to_path_buf()),
            source,
        },
        other => other,
    })
}

/// The config that governs `path`, for a tool about to act on `src`.
///
/// For a `.tmt` document: the vault's file, then each folder layer down to `path`, then the
/// document's own declarations on top, each layer winning over the ones before it. With no vault to
/// find there are no file layers: the document's own declarations are used, and failing that the
/// defaults.
///
/// For a `.ctmt` file, [`config_for_data`]: its own declarations alone.
pub fn config_for(path: Option<&Path>, src: &str) -> Config {
    let is_ctmt = path.is_some_and(|p| p.extension().and_then(|e| e.to_str()) == Some("ctmt"));
    if is_ctmt {
        return config_for_data(path, src);
    }
    let mut layers = path
        .and_then(find_stack)
        .map(|stack| stack.layers)
        .unwrap_or_default();
    if let Ok(doc) = tomet_ast_parser::parse_document(src) {
        let mut own = ConfigLayer::from_doc(&doc);
        own.restrict_to(Host::Tmt);
        layers.push(own);
    }
    Config::from_layers(&layers)
}

/// The config of a `.ctmt` file `src`, read from `path`: its own declarations and nothing under
/// them (the module docs say why). The vault's own file is one too, and its declarations are the
/// vault's.
pub fn config_for_data(path: Option<&Path>, src: &str) -> Config {
    let host = if path.is_some_and(is_vault_file) {
        Host::Vault
    } else {
        Host::Ctmt
    };
    let mut own = tomet_ast_parser::parse_data_document(src)
        .map(|doc| ConfigLayer::from_doc(&doc))
        .unwrap_or_default();
    own.restrict_to(host);
    Config::from_layers([&own])
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    /// A fresh directory, removed on drop.
    struct Dir(PathBuf);

    impl Dir {
        fn new(tag: &str) -> Self {
            let unique = format!(
                "tomet_load_config_{tag}_{}_{}",
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap()
                    .as_nanos()
            );
            let dir = std::env::temp_dir().join(unique);
            fs::create_dir_all(&dir).unwrap();
            Dir(dir)
        }

        fn write(&self, rel: &str, text: &str) -> PathBuf {
            let path = self.0.join(rel);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(&path, text).unwrap();
            path
        }
    }

    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn no_vault_file_means_no_vault() {
        let dir = Dir::new("none");
        let note = dir.write("a/note.tmt", "");
        assert!(find_vault(&note).is_none());
    }

    #[test]
    fn the_old_names_are_not_read() {
        let dir = Dir::new("old");
        dir.write("default.config.tmt", "::format(link: { no_space: true })\n");
        dir.write("tomet.config.tmt", "::format(link: { no_space: true })\n");
        dir.write("vault.config.tmt", "::format(link: { no_space: true })\n");
        let note = dir.write("note.tmt", "");
        assert!(find_vault(&note).is_none());
    }

    #[test]
    fn the_vault_is_the_directory_holding_the_vault_file() {
        let dir = Dir::new("root");
        let vault_file = dir.write(VAULT_FILE, "::kind(vault)\n");
        let note = dir.write("a/b/note.tmt", "");
        let (_, file, root) = find_vault(&note).expect("a vault");
        assert_eq!(file, vault_file);
        assert_eq!(root, dir.0);
    }

    #[test]
    fn folder_configs_stack_with_the_nearer_one_winning() {
        let dir = Dir::new("stack");
        dir.write(
            VAULT_FILE,
            "::format(element: (table: (max_col_width: 50), link: (no_space: true)))\n::macro(m: \"vault\", v: \"vault\")\n",
        );
        dir.write(
            "a/self.tmt",
            "::format(element: (table: (max_col_width: 60)))\n::macro(m: \"outer\")\n",
        );
        dir.write(
            "a/b/self.tmt",
            "::format(element: (table: (max_col_width: 70)))\n::macro(m: \"inner\")\n",
        );
        let deep = dir.write("a/b/note.tmt", "");
        let shallow = dir.write("a/note.tmt", "");

        let (deep_cfg, _, _) = find_vault(&deep).unwrap();
        assert_eq!(deep_cfg.format.table_max_col_width, Some(70));
        assert_eq!(
            deep_cfg.format.link_target_colon,
            Some(tomet_style::ColonSpacing::Tight),
            "the vault's sibling key survives"
        );
        assert_eq!(
            deep_cfg.macros["m"],
            tomet_ast::Value::Scalar(tomet_scalar::Scalar::Text("inner".to_string()))
        );
        assert_eq!(
            deep_cfg.macros["v"],
            tomet_ast::Value::Scalar(tomet_scalar::Scalar::Text("vault".to_string()))
        );

        let (shallow_cfg, _, _) = find_vault(&shallow).unwrap();
        assert_eq!(shallow_cfg.format.table_max_col_width, Some(60));
        assert_eq!(
            shallow_cfg.macros["m"],
            tomet_ast::Value::Scalar(tomet_scalar::Scalar::Text("outer".to_string()))
        );
    }

    #[test]
    fn a_folder_config_beside_the_vault_config_stacks_on_it() {
        let dir = Dir::new("rootfolder");
        dir.write(
            VAULT_FILE,
            "::format(element: (table: (max_col_width: 50)))\n",
        );
        dir.write(
            "self.tmt",
            "::format(element: (table: (max_col_width: 90)))\n",
        );
        let note = dir.write("note.tmt", "");
        let (cfg, _, _) = find_vault(&note).unwrap();
        assert_eq!(cfg.format.table_max_col_width, Some(90));
    }

    #[test]
    fn a_folder_entry_file_is_an_ordinary_document_that_is_also_a_layer() {
        let dir = Dir::new("entry_document");
        dir.write(VAULT_FILE, "::format(element: (link: (no_space: true)))\n");
        let entry = dir.write(
            "a/self.tmt",
            "::format(element: (table: (max_col_width: 60)))\n\n=[ Folder A ]\n\nIts own body.\n",
        );
        let (cfg, _, _) = find_vault(&entry).unwrap();
        assert_eq!(cfg.format.table_max_col_width, Some(60));
        assert_eq!(
            cfg.format.link_target_colon,
            Some(tomet_style::ColonSpacing::Tight)
        );
    }

    #[test]
    fn the_vault_names_the_entry_file() {
        let dir = Dir::new("entry_custom");
        dir.write(
            VAULT_FILE,
            "::workspace(folder: (entry: index.tmt))\n::format(element: (table: (max_col_width: 50)))\n",
        );
        dir.write(
            "a/index.tmt",
            "::format(element: (table: (max_col_width: 61)))\n",
        );
        dir.write(
            "b/self.tmt",
            "::format(element: (table: (max_col_width: 62)))\n",
        );
        let named = dir.write("a/note.tmt", "");
        let default_name = dir.write("b/note.tmt", "");
        let (cfg, _, _) = find_vault(&named).unwrap();
        assert_eq!(cfg.format.table_max_col_width, Some(61));
        assert_eq!(cfg.workspace.folder_entry(), "index.tmt");
        let (cfg, _, _) = find_vault(&default_name).unwrap();
        assert_eq!(
            cfg.format.table_max_col_width,
            Some(50),
            "`self.tmt` is an ordinary file when the vault names another entry"
        );
    }

    #[test]
    fn a_folder_cannot_rename_the_entry_file() {
        let dir = Dir::new("entry_folder_rename");
        dir.write(VAULT_FILE, "::kind(vault)\n");
        dir.write(
            "a/self.tmt",
            "::workspace(folder: (entry: other.tmt))\n::format(element: (table: (max_col_width: 61)))\n",
        );
        dir.write(
            "a/b/other.tmt",
            "::format(element: (table: (max_col_width: 99)))\n",
        );
        dir.write(
            "a/b/self.tmt",
            "::format(element: (table: (max_col_width: 62)))\n",
        );
        let note = dir.write("a/b/note.tmt", "");
        let (cfg, _, _) = find_vault(&note).unwrap();
        assert_eq!(cfg.workspace.folder_entry(), "self.tmt");
        assert_eq!(cfg.format.table_max_col_width, Some(62));
    }

    #[test]
    fn an_entry_name_that_is_not_a_file_name_is_not_obeyed() {
        let dir = Dir::new("entry_invalid");
        dir.write(
            VAULT_FILE,
            "::workspace(folder: (entry: \"../self.tmt\"))\n",
        );
        dir.write(
            "a/self.tmt",
            "::format(element: (table: (max_col_width: 61)))\n",
        );
        let note = dir.write("a/note.tmt", "");
        let (cfg, _, _) = find_vault(&note).unwrap();
        assert_eq!(cfg.workspace.folder_entry(), "self.tmt");
        assert_eq!(cfg.format.table_max_col_width, Some(61));
    }

    #[test]
    fn the_nearest_vault_file_ends_the_walk() {
        let dir = Dir::new("nested");
        dir.write(VAULT_FILE, "::format(element: (link: (no_space: true)))\n");
        dir.write(&format!("inner/{VAULT_FILE}"), "::kind(vault)\n");
        let note = dir.write("inner/note.tmt", "");
        let (cfg, file, root) = find_vault(&note).unwrap();
        assert_eq!(root, dir.0.join("inner"));
        assert_eq!(file, dir.0.join("inner").join(VAULT_FILE));
        assert_eq!(
            cfg.format.link_target_colon, None,
            "the outer vault does not leak in"
        );
    }

    #[test]
    fn a_folder_config_cannot_set_what_only_the_vault_sets() {
        let dir = Dir::new("vaultonly");
        dir.write(VAULT_FILE, "::workspace(ignore: (\"target\"))\n");
        dir.write(
            "a/self.tmt",
            "::workspace(ignore: (\"elsewhere\"))\n::format(element: (link: (no_space: true)))\n",
        );
        let note = dir.write("a/note.tmt", "");
        let (cfg, _, _) = find_vault(&note).unwrap();
        assert_eq!(cfg.workspace.ignore, vec!["target".to_string()]);
        assert_eq!(
            cfg.format.link_target_colon,
            Some(tomet_style::ColonSpacing::Tight),
            "the rest of that folder config still applies"
        );
    }

    #[test]
    fn the_document_config_is_the_top_layer() {
        let dir = Dir::new("document");
        dir.write(
            VAULT_FILE,
            "::format(element: (table: (max_col_width: 50), link: (no_space: true)))\n",
        );
        let note = dir.write("note.tmt", "");
        let src = "::format(element: (table: (max_col_width: 99)))\n";
        let cfg = config_for(Some(&note), src);
        assert_eq!(cfg.format.table_max_col_width, Some(99));
        assert_eq!(
            cfg.format.link_target_colon,
            Some(tomet_style::ColonSpacing::Tight)
        );
    }

    #[test]
    fn without_a_vault_the_document_config_alone_applies() {
        let dir = Dir::new("lone");
        let note = dir.write("note.tmt", "");
        let cfg = config_for(Some(&note), "::format(element: (link: (no_space: true)))\n");
        assert_eq!(
            cfg.format.link_target_colon,
            Some(tomet_style::ColonSpacing::Tight)
        );
    }

    #[test]
    fn a_ctmt_file_is_decided_by_its_own_declarations_alone() {
        let dir = Dir::new("ctmt_format");
        dir.write(
            VAULT_FILE,
            "::format(tuple { layout: auto, max_width: 80, multiline_comma: always })\n\
             ::macro(m: \"vault\")\n",
        );
        dir.write("self.tmt", "::format(element: (link: (no_space: true)))\n");
        let data = dir.write("shelf.ctmt", "");
        let src =
            "::format(tuple { layout: auto, max_width: 40 })\n\nbook {\n  title: \"Guide\"\n}\n";
        let cfg = config_for(Some(&data), src);
        assert_eq!(
            cfg.format.resolved_tuple_layout(),
            Some(tomet_style::TupleLayout::Auto {
                max_width: 40,
                expand_nested: true,
            })
        );
        assert_eq!(
            cfg.format.tuple_multiline_comma, None,
            "the vault's settings are for its documents"
        );
        assert_eq!(cfg.format.link_target_colon, None, "nor a folder's");
        assert!(cfg.macros.is_empty());
    }

    #[test]
    fn the_vault_file_reads_as_the_vaults_own_declarations() {
        let dir = Dir::new("vault_file_itself");
        let src = "::kind(vault)\n::field(author: (type: string))\n\
                   ::workspace(ignore: (\"target\"))\n::format(element: (link: (no_space: true)))\n";
        let vault_file = dir.write(VAULT_FILE, src);
        let cfg = config_for(Some(&vault_file), src);
        assert!(cfg.meta.fields.contains_key("author"));
        assert_eq!(cfg.workspace.ignore, vec!["target".to_string()]);
        assert_eq!(
            cfg.format.link_target_colon,
            Some(tomet_style::ColonSpacing::Tight)
        );

        // The same text in another `.ctmt` is other data, which declares neither.
        let other = dir.write("other.ctmt", src);
        let cfg = config_for(Some(&other), src);
        assert!(cfg.meta.fields.is_empty());
        assert!(cfg.workspace.ignore.is_empty());
    }

    #[test]
    fn a_vault_registers_its_files_and_a_folder_does_not() {
        let dir = Dir::new("registrations");
        dir.write(VAULT_FILE, "::blueprint(a: @file(a.blueprint.tmt))\n");
        dir.write("sub/self.tmt", "::blueprint(b: @file(b.blueprint.tmt))\n");
        let note = dir.write("sub/note.tmt", "");
        let (cfg, _, _) = find_vault(&note).unwrap();
        assert_eq!(cfg.registry.blueprints, vec!["a.blueprint.tmt".to_string()]);
    }
}
