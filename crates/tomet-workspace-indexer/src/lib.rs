//! =[ tomet-indexer ]
//!
//! Directory scanning, file classification, ignore filtering, and metadata cataloging
//! for Tomet workspaces.
//!
//! =[ Architecture & Responsibilities ]
//!
//! - (Workspace Scanning & Classification Domain)
//!   -| `tomet-indexer` discovers `.tmt` and `.md` files across a workspace directory tree.
//!    | It respects `.gitignore`, hidden files, and `ignore_files` rules configured in
//!    | `default.config.tmt` / `tomet.config.tmt`.
//!    | Standalone cotomet files (`.ctmt`) are not documents and are not indexed; only
//!    | [`collect_tm_and_ctmt_files`] reaches them, for the commands that parse or reformat.
//!    | Used by CLI commands (`check`, `export`, `format`, `lint`) and TUI components
//!    | (Explorer, BatchMeta, Migration view).
//! - (Core Capabilities)
//!   -| Path Filtering & Discovery: Fast directory walks using `ignore::WalkBuilder`.
//!    | Metadata Extraction: Extracts `::meta` and `::config` key-value pairs without full AST retention.
//!    | Stateful Workspace Index ([`workspace_scan::WorkspaceIndex`]): Flat in-memory catalog
//!    | with zero-I/O derived views, compaction of single-child directory chains, and incremental updates.
//!
//! Split out of `tomet-tui`'s `engine::batch_meta` module so it is reusable outside
//! the TUI without pulling in ratatui/crossterm dependencies.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use ignore::WalkBuilder;
use tomet_ast::{Tuple, Value};
use tomet_ast_parser::parse_document;
use tomet_config::PrinterConfig;
use tomet_scalar::Scalar;
use tomet_semantics::{classify_attribute_lenient, classify_std_lenient};

pub mod workspace_scan;

/// What a relative path written *inside* a document means, resolved
/// against the document and the project it belongs to.
///
/// Three cases, decided by this project's author for links and applied
/// wherever a document names a path:
///
/// - absolute -- an OS-absolute path, taken as given;
/// - starting with `./` or `../` -- relative to the referencing file's
///   own directory;
/// - anything else -- relative to the *project root*, not to the
///   process's working directory.
///
/// The last is the one that is easy to get wrong by doing nothing.
/// `::config(export: path)` did exactly that: it handed the string
/// straight to `fs::write`, so `tmtroot/readme.tmt` declaring
/// `README.ja.md` wrote to the repository root or to `docs/` depending
/// on where you happened to be standing. Running the export from the
/// right directory made it look correct.
pub fn resolve_document_relative(source: &Path, target: &str, project_root: &Path) -> PathBuf {
    let target_path = Path::new(target);

    if target_path.is_absolute() {
        return target_path.to_path_buf();
    }

    if target.starts_with("./") || target.starts_with("../") {
        return match source.parent() {
            Some(parent) => normalize_join(parent, target_path),
            None => target_path.to_path_buf(),
        };
    }

    normalize_join(project_root, target_path)
}

/// `base.join(target)` with `.` dropped and `..` popped, so the result
/// has no traversal components left in it.
pub fn normalize_join(base: &Path, target: &Path) -> PathBuf {
    let mut result = base.to_path_buf();
    for component in target.components() {
        match component {
            std::path::Component::ParentDir => {
                result.pop();
            }
            std::path::Component::CurDir => {}
            other => result.push(other.as_os_str()),
        }
    }
    result
}

/// Whether `path` matches one of `ignore_patterns` (each pattern
/// matched against the path both as given and relative to `root`, with
/// a directory-prefix or exact-segment match).
pub fn is_path_ignored(path: &Path, root: Option<&Path>, ignore_patterns: &[String]) -> bool {
    if ignore_patterns.is_empty() {
        return false;
    }
    let path_str = path.to_string_lossy().replace('\\', "/");
    let rel_str = if let Some(r) = root {
        path.strip_prefix(r)
            .map(|p| p.to_string_lossy().replace('\\', "/"))
            .unwrap_or_else(|_| path_str.clone())
    } else {
        path_str.clone()
    };
    let rel_clean = rel_str.trim_start_matches('/');

    for pat in ignore_patterns {
        let pat_clean = pat.trim().replace('\\', "/");
        let pat_clean = pat_clean.trim_matches('/');
        if pat_clean.is_empty() {
            continue;
        }
        if rel_clean == pat_clean
            || rel_clean.starts_with(&format!("{pat_clean}/"))
            || path_str.ends_with(&format!("/{pat_clean}"))
            || path_str.ends_with(pat_clean)
            || path_str.contains(&format!("/{pat_clean}/"))
        {
            return true;
        }
    }
    false
}

/// Whether `path` sits inside the configured `::cache(dir: ...)` directory.
///
/// `cache.dir` is declared relative to the vault root (`root`), so only paths inside
/// `<root>/<dir>` (or `<dir>` when `root` is `None` or `path` is relative against an absolute
/// `root`) match — unlike `workspace.ignore`, a segment match deeper in the tree such as
/// `docs/<dir>` is not excluded.
fn is_in_cache_dir(path: &Path, root: Option<&Path>, config: &PrinterConfig) -> bool {
    let Some(dir) = config.cache.dir.as_deref() else {
        return false;
    };
    let dir_normalized = dir.trim().replace('\\', "/");
    let dir_path = normalize_join(Path::new(""), Path::new(&dir_normalized));
    if dir_path.as_os_str().is_empty() {
        return false;
    }
    let path_clean = normalize_join(Path::new(""), path);
    if let Some(r) = root {
        let root_clean = normalize_join(Path::new(""), r);
        let cache_root = normalize_join(&root_clean, &dir_path);
        if path_clean.starts_with(&cache_root) {
            return true;
        }
        if path_clean.is_relative() && root_clean.is_absolute() {
            return path_clean.starts_with(&dir_path);
        }
        false
    } else {
        path_clean.starts_with(&dir_path)
    }
}

/// Whether the sweep skips `p`: not part of the vault, in it and left alone, or inside the
/// configured `::cache(dir: ...)` directory.
///
/// The two workspace lists answer different questions and only this one takes
/// both. `ignore` says a path is not the vault's; `unswept` says it is,
/// and is not processed -- the frozen corpus is skipped because a stale
/// export there is the coverage, not because the repository lacks it.
/// Reference resolution asks only the first, which is why a document can
/// name `tests/fixtures` and cannot name a path outside the vault.
pub fn is_path_unswept(p: &Path, config_root: Option<&Path>, config: &PrinterConfig) -> bool {
    is_path_ignored(p, config_root, &config.workspace.ignore)
        || is_path_ignored(p, config_root, &config.workspace.unswept)
        || is_in_cache_dir(p, config_root, config)
}

/// Whether the sweep would leave `path` alone under `config`, judged the
/// same way whether the path came from a walk or from the command line.
///
/// Both sides are made absolute first, so a relative argument and a
/// relative `config_root` cannot disagree about where the file is. A
/// caller that writes to files it was handed by name (`format -i`,
/// `refactor -i`) asks this before touching one: the sweep's exclusions
/// only protect what the sweep finds.
pub fn is_excluded_by_config(path: &Path, config_root: &Path, config: &PrinterConfig) -> bool {
    let path = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let root = std::fs::canonicalize(config_root).unwrap_or_else(|_| config_root.to_path_buf());
    is_path_unswept(&path, Some(&root), config)
}

/// Collects every `.tmt`/`.tmt` file under `path` (or just `path` itself
/// if it's a single file), auto-discovering the nearest
/// `default.config.tmt`/`tomet.config.tmt` for `ignore_files` rules.
pub fn collect_tm_files(path: &Path) -> Vec<PathBuf> {
    let (config, _, config_root) = tomet_load_config::find_config_file(path).unwrap_or_else(|| {
        (
            PrinterConfig::default(),
            path.to_path_buf(),
            path.to_path_buf(),
        )
    });
    collect_tm_files_with_config(path, &config, &config_root)
}

/// Same as [`collect_tm_files`] but with an explicit `config`/
/// `config_root` instead of auto-discovering one.
pub fn collect_tm_files_with_config(
    path: &Path,
    config: &PrinterConfig,
    config_root: &Path,
) -> Vec<PathBuf> {
    collect_files(path, is_tm_file, |p| {
        is_path_unswept(p, Some(config_root), config)
    })
}

/// Collects every `.tmt`/`.tm` document the vault holds under `path`, the way
/// [`collect_tm_files_with_config`] does, except that the `unswept` ones are collected too.
///
/// `unswept` says a path is in the vault and is left alone by a sweep; it is still a document of
/// the vault, so whatever assembles the vault's documents (rather than sweeping them) asks this.
/// Only `ignore` takes a path out.
pub fn collect_vault_tm_files_with_config(
    path: &Path,
    config: &PrinterConfig,
    config_root: &Path,
) -> Vec<PathBuf> {
    collect_files(path, is_tm_file, |p| {
        is_path_ignored(p, Some(config_root), &config.workspace.ignore)
            || is_in_cache_dir(p, Some(config_root), config)
    })
}

/// Collects every `.tmt`/`.tm` document and every `.ctmt` cotomet file under
/// `path`, the way [`collect_tm_files`] collects documents alone.
///
/// A `.ctmt` is data, not a document: it has no vocabulary, no headings and
/// nothing to link to, so the index, the vault and the link checker keep
/// using [`collect_tm_files`]. This is for the commands that read a file only
/// to parse or reformat it (`check`, `format`), and so can take both.
pub fn collect_tm_and_ctmt_files(path: &Path) -> Vec<PathBuf> {
    let (config, _, config_root) = tomet_load_config::find_config_file(path).unwrap_or_else(|| {
        (
            PrinterConfig::default(),
            path.to_path_buf(),
            path.to_path_buf(),
        )
    });
    collect_tm_and_ctmt_files_with_config(path, &config, &config_root)
}

/// Same as [`collect_tm_and_ctmt_files`] but with an explicit `config`/
/// `config_root` instead of auto-discovering one.
pub fn collect_tm_and_ctmt_files_with_config(
    path: &Path,
    config: &PrinterConfig,
    config_root: &Path,
) -> Vec<PathBuf> {
    collect_files(
        path,
        |p| is_tm_file(p) || is_ctmt_file(p),
        |p| is_path_unswept(p, Some(config_root), config),
    )
}

/// Every file under `path` that `accept` takes and `skip` does not. A single file given as `path`
/// is judged by `accept` alone.
fn collect_files(
    path: &Path,
    accept: impl Fn(&Path) -> bool,
    skip: impl Fn(&Path) -> bool,
) -> Vec<PathBuf> {
    let mut files = Vec::new();
    if path.is_file() {
        if accept(path) {
            files.push(path.to_path_buf());
        }
    } else if path.is_dir() {
        for entry in WalkBuilder::new(path)
            .hidden(false)
            .git_ignore(true)
            .build()
            .filter_map(|e| e.ok())
            .filter(|e| e.file_type().is_some_and(|ft| ft.is_file()))
        {
            let p = entry.path();
            if skip(p) {
                continue;
            }
            if accept(p) {
                files.push(p.to_path_buf());
            }
        }
    }
    files.sort();
    files
}

/// Every non-ignored path under `path` (or just `path` itself if it's a
/// single file) -- no extension filtering at all, unlike
/// `collect_tm_files`/`WorkspaceIndex`. The shared, lowest-level walk
/// primitive other extension-filtered scans (this crate's own
/// `collect_tm_files_with_config`, `workspace_scan`'s `WorkspaceIndex`,
/// and `tomet-links`'s existence checks) can build on, so
/// `.hidden(false)`/`.git_ignore(true)`/`is_path_ignored` semantics can't
/// drift between independently-configured `WalkBuilder`s.
pub fn collect_all_paths_with_config(
    path: &Path,
    config: &PrinterConfig,
    config_root: &Path,
) -> std::collections::HashSet<PathBuf> {
    let mut paths = std::collections::HashSet::new();
    if path.is_file() {
        paths.insert(path.to_path_buf());
    } else if path.is_dir() {
        for entry in WalkBuilder::new(path)
            .hidden(false)
            .git_ignore(true)
            .build()
            .filter_map(|e| e.ok())
            // Directories are in the set too. Its one consumer is the
            // link checker, and `@dir(docs/spec)` names one -- a perfectly
            // ordinary thing for an index page to write, and one that
            // reported broken for as long as this collected only files.
            .filter(|e| e.file_type().is_some_and(|ft| ft.is_file() || ft.is_dir()))
        {
            let p = entry.path();
            // `ignore` only, deliberately: `unswept` says a path is in
            // the vault and not processed, and a reference to it is
            // therefore fine. Asking both here is what made
            // `@dir(tests/fixtures)` report broken while the directory
            // sat committed in the repository.
            if is_path_ignored(p, Some(config_root), &config.workspace.ignore) {
                continue;
            }
            paths.insert(p.to_path_buf());
        }
    }
    paths
}

/// Whether `p` is a standalone cotomet file (`.ctmt`).
pub fn is_ctmt_file(p: &Path) -> bool {
    p.extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("ctmt"))
}

/// Whether `p` is a tomet document file (`.tmt` or `.tm`).
pub fn is_tm_file(p: &Path) -> bool {
    p.extension()
        .and_then(|ext| ext.to_str())
        .map(|ext| ext.eq_ignore_ascii_case("tm") || ext.eq_ignore_ascii_case("tmt"))
        .unwrap_or(false)
}

/// One file's queryable facts, keyed by the dotted paths a
/// `$filter(...)` predicate writes: `path`, `filename`, `kind`, `meta`
/// and everything under it.
///
/// The distinction from [`extract_metadata`] is the value type.
/// `extract_metadata` collapses to `String` because its consumer is the
/// TUI's batch metadata editor, where every field is about to be shown
/// and typed into a text box. A predicate needs the value itself: a list
/// of tags has to stay a list for `contains` to look inside it, and a
/// number has to stay a number for `gt` to order it.
///
/// `::config` is deliberately absent. It configures export and printing,
/// not what the document *is*, so filtering an index on it would be
/// filtering on machinery.
#[derive(Debug, Clone, PartialEq)]
pub struct FileMetadata {
    /// As found on disk.
    pub path: PathBuf,
    pub fields: BTreeMap<String, Value>,
}

/// Reads every `.tmt` under `path` and returns what each one can be
/// queried on.
///
/// The walk is [`collect_tm_files_with_config`]'s, so `ignore`/`unswept`
/// mean here exactly what they mean everywhere else. A file that does not
/// parse contributes no row: `tomet check` is where a parse error is
/// reported, and failing the whole index for one bad file elsewhere in
/// the vault would be the wrong trade.
///
/// This is the only part of `$filter(...)` that touches the disk. The
/// pass that consumes the table is pure and lives a layer below, in
/// `tomet-transform`.
pub fn collect_metadata_table(
    path: &Path,
    config: &PrinterConfig,
    config_root: &Path,
) -> Vec<FileMetadata> {
    collect_tm_files_with_config(path, config, config_root)
        .into_iter()
        .filter_map(|file| {
            let src = std::fs::read_to_string(&file).ok()?;
            let doc = parse_document(&src).ok()?;
            let fields = document_fields(&doc, &file, config_root);
            Some(FileMetadata { path: file, fields })
        })
        .collect()
}

/// The queryable facts of one already-parsed document. Pure -- split out
/// from [`collect_metadata_table`] so the shape of a row can be tested
/// without a directory on disk.
///
/// `path` is measured from the project root and written with forward
/// slashes, which is the spelling [`resolve_document_relative`] reads back
/// and the spelling a generated `@file(...)` has to carry.
pub fn document_fields(
    doc: &tomet_ast::Document,
    file: &Path,
    project_root: &Path,
) -> BTreeMap<String, Value> {
    let mut fields = BTreeMap::new();

    let rel = file
        .strip_prefix(project_root)
        .unwrap_or(file)
        .to_string_lossy()
        .replace('\\', "/");
    fields.insert("path".to_string(), Value::Scalar(Scalar::Text(rel)));
    if let Some(name) = file.file_name().and_then(|n| n.to_str()) {
        fields.insert(
            "filename".to_string(),
            Value::Scalar(Scalar::Text(name.to_string())),
        );
    }
    if let Some(kind) = tomet_attribute::document_kind(doc) {
        fields.insert("kind".to_string(), Value::Scalar(Scalar::Text(kind)));
    }
    if let Some(meta) = tomet_attribute::document_meta(doc) {
        flatten_into("meta", &meta, &mut fields);
    }

    fields
}

/// Records `value` at `prefix`, then every path beneath it.
///
/// A tuple is recorded *and* its named entries descended into, so both
/// `meta` and `meta.title` are present -- the first is what `exists(meta)`
/// asks about, the second what `eq(meta.title, "...")` does. Its unnamed
/// entries are not descended into: `meta.tags` is the tuple itself, because
/// `contains` is how its items are asked about and a position is not
/// something a predicate can write.
fn flatten_into(prefix: &str, value: &Value, out: &mut BTreeMap<String, Value>) {
    out.insert(prefix.to_string(), value.clone());
    if let Value::Tuple(tuple) = value {
        flatten_bindings_into(prefix, tuple.bindings(), out);
    }
}

fn flatten_bindings_into(
    prefix: &str,
    bindings: &tomet_ast::Bindings,
    out: &mut BTreeMap<String, Value>,
) {
    for (key, member) in bindings.named() {
        let child_prefix = format!("{prefix}.{key}");
        match member {
            tomet_ast::Member::Value(child) => flatten_into(&child_prefix, child, out),
            tomet_ast::Member::Scope(scope) => {
                flatten_bindings_into(&child_prefix, scope.bindings(), out);
            }
        }
    }
}

pub fn extract_metadata(src: &str) -> BTreeMap<String, String> {
    let mut map = BTreeMap::new();
    if let Ok(doc) = parse_document(src) {
        tomet_tree::for_each_element(&doc, |el| {
            let kind = classify_std_lenient(el.as_view());
            if kind.as_str() == "meta" {
                collect_meta(&el.data, &mut map);
            }
        });
        tomet_tree::for_each_attribute(&doc, |declaration| {
            if classify_attribute_lenient(declaration).as_str() == "meta"
                && let Some(Value::Tuple(tuple)) =
                    tomet_semantics::data::attribute_entries(declaration)
            {
                // `::meta(k: v)` holds the fields in its parentheses: `meta.k`.
                for (k, member) in tuple.bindings().named() {
                    insert_meta_member(&format!("meta.{k}"), member, &mut map);
                }
            }
        });
    }
    map
}

/// The fields of one `@meta` element: the `{meta}` group as `meta.key`, the `(args)` as `meta.(args).key`.
fn collect_meta(data: &tomet_ast::Data, map: &mut BTreeMap<String, String>) {
    if let Some(meta) = &data.meta {
        for (k, member) in meta.named() {
            insert_meta_member(&format!("meta.{k}"), member, map);
        }
    }
    if let Some(args) = &data.args {
        for (k, member) in args.bindings().named() {
            insert_meta_member(&format!("meta.(args).{k}"), member, map);
        }
    }
}

/// Flattens a keyed member into dotted `prefix.key` entries for [`extract_metadata`].
fn insert_meta_member(
    prefix: &str,
    member: &tomet_ast::Member,
    map: &mut BTreeMap<String, String>,
) {
    match member {
        tomet_ast::Member::Value(value) => insert_meta_value(prefix, value, map),
        tomet_ast::Member::Scope(scope) => {
            if scope.is_empty() {
                map.insert(prefix.to_string(), "{}".to_string());
            } else {
                for (k, child) in scope.named() {
                    insert_meta_member(&format!("{prefix}.{k}"), child, map);
                }
            }
        }
    }
}

/// Flattens nested named maps into dotted `prefix.key` entries for [`extract_metadata`],
/// keeping scalars, unnamed lists, and empty tuples at `prefix`.
fn insert_meta_value(prefix: &str, value: &Value, map: &mut BTreeMap<String, String>) {
    if let Value::Tuple(tuple) = value
        && !tuple.is_empty()
        && tuple.has_no_items()
    {
        for (k, member) in tuple.bindings().named() {
            insert_meta_member(&format!("{prefix}.{k}"), member, map);
        }
    } else {
        map.insert(prefix.to_string(), value_to_string(value));
    }
}

fn tuple_to_string(tuple: &Tuple) -> String {
    if tuple.is_empty() {
        return "()".to_string();
    }
    let mut parts = Vec::with_capacity(tuple.len());
    for item in tuple.items() {
        parts.push(value_to_string(item));
    }
    for (key, member) in tuple.bindings().entries() {
        let rendered = match member {
            tomet_ast::Member::Value(v) => format!("{key}: {}", value_to_string(v)),
            tomet_ast::Member::Scope(s) => format!("{key} {}", scope_to_string(s)),
        };
        parts.push(rendered);
    }
    format!("({})", parts.join(", "))
}

fn scope_to_string(scope: &tomet_ast::Scope) -> String {
    if scope.is_empty() {
        return "{}".to_string();
    }
    let parts: Vec<_> = scope
        .entries()
        .map(|(key, member)| match member {
            tomet_ast::Member::Value(v) => format!("{key}: {}", value_to_string(v)),
            tomet_ast::Member::Scope(s) => format!("{key} {}", scope_to_string(s)),
        })
        .collect();
    format!("{{ {} }}", parts.join(", "))
}

fn value_to_string(v: &Value) -> String {
    if let Some(text) = v.as_scalar().and_then(|s| s.text()) {
        return text.into_owned();
    }
    match v {
        // A hole and a type seat are a blueprint's, and have no value to index.
        Value::Scalar(_) | Value::Hole(_) | Value::TypeSlot(_) => String::new(),
        Value::Tuple(tuple) => tuple_to_string(tuple),
        Value::Constructor(name, args) => {
            format!("{name}{}", tuple_to_string(args))
        }
        Value::Element(el) => {
            let name = el.name.to_string();
            match &el.data.args {
                Some(args) => format!("@{name}{}", tuple_to_string(args)),
                None => format!("@{name}"),
            }
        }
        Value::Expr(interp) => interp.to_string(),
        Value::Blocks(blocks) => format!("<{} block(s)>", blocks.len()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_is_path_ignored_matches_directory_prefix() {
        let root = Path::new("/workspace");
        let ignore_files = vec!["00-09 System/01 Apps/obsidian".to_string()];
        let ignored_file = root.join("00-09 System/01 Apps/obsidian/note.md");
        let normal_file = root.join("00-09 System/01 Apps/other/note.md");

        assert!(is_path_ignored(&ignored_file, Some(root), &ignore_files));
        assert!(!is_path_ignored(&normal_file, Some(root), &ignore_files));
    }

    #[test]
    fn test_is_path_ignored_with_config_from_settings() {
        let settings_src = r#"::workspace(
  ignore: ("00-09 System/01 Apps/obsidian")
)
"#;
        let cfg =
            tomet_config::load_config_from_str(settings_src).expect("failed to parse settings");
        let root = Path::new("/workspace");
        let ignored_file = root.join("00-09 System/01 Apps/obsidian/note.md");
        assert!(is_path_ignored(
            &ignored_file,
            Some(root),
            &cfg.workspace.ignore
        ));
    }

    #[test]
    fn test_extract_metadata_collects_meta_fields() {
        let src = "::meta(author: Alice)\n\n#[Doc]\n";
        let map = extract_metadata(src);
        assert_eq!(map.get("meta.author"), Some(&"Alice".to_string()));
    }

    #[test]
    fn test_extract_metadata_flattens_nested_dotted_and_scoped_fields() {
        for src in [
            "::meta(url.wiki: \"https://example.test\", tags: (rust, cli))\n\n#[Doc]\n",
            "::meta(url { wiki: \"https://example.test\" }, tags: (rust, cli))\n\n#[Doc]\n",
        ] {
            let map = extract_metadata(src);
            assert_eq!(
                map.get("meta.url.wiki"),
                Some(&"https://example.test".to_string()),
                "{src}"
            );
            assert_eq!(map.get("meta.url"), None, "{src}");
            assert_eq!(
                map.get("meta.tags"),
                Some(&"(rust, cli)".to_string()),
                "{src}"
            );
        }

        let elem_src = "@meta(url.wiki: \"https://args.test\"){ url.main: \"https://val.test\" }\n";
        let elem_map = extract_metadata(elem_src);
        assert_eq!(
            elem_map.get("meta.url.main"),
            Some(&"https://val.test".to_string())
        );
        assert_eq!(elem_map.get("meta.url"), None);
        assert_eq!(
            elem_map.get("meta.(args).url.wiki"),
            Some(&"https://args.test".to_string())
        );
        assert_eq!(elem_map.get("meta.(args).url"), None);
    }

    #[test]
    fn test_collect_tm_files_finds_tm_and_tmt_only() {
        let dir = std::env::temp_dir().join(format!("tm_indexer_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("a.tmt"), "#[A]\n").unwrap();
        std::fs::write(dir.join("b.tmt"), "#[B]\n").unwrap();
        std::fs::write(dir.join("c.md"), "# C\n").unwrap();

        let files = collect_tm_files(&dir);
        let names: Vec<_> = files
            .iter()
            .filter_map(|p| p.file_name().and_then(|n| n.to_str()))
            .collect();
        assert_eq!(names, vec!["a.tmt", "b.tmt"]);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_collect_tm_and_ctmt_files_adds_ctmt_and_leaves_the_document_sweep_alone() {
        let dir = std::env::temp_dir().join(format!("tm_indexer_ctmt_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("sub")).unwrap();
        std::fs::write(dir.join("a.tmt"), "#[A]\n").unwrap();
        std::fs::write(dir.join("sub/catasto.ctmt"), "k: v\n").unwrap();
        std::fs::write(dir.join("c.md"), "# C\n").unwrap();

        let names = |files: Vec<PathBuf>| -> Vec<String> {
            files
                .iter()
                .filter_map(|p| p.file_name().and_then(|n| n.to_str()).map(String::from))
                .collect()
        };
        assert_eq!(
            names(collect_tm_and_ctmt_files(&dir)),
            ["a.tmt", "catasto.ctmt"]
        );
        assert_eq!(names(collect_tm_files(&dir)), ["a.tmt"]);
        // a file named outright is taken by the same rule
        assert_eq!(
            collect_tm_and_ctmt_files(&dir.join("sub/catasto.ctmt")),
            [dir.join("sub/catasto.ctmt")]
        );

        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[cfg(test)]
mod unswept_tests {
    use super::*;

    fn config(ignore: &[&str], unswept: &[&str]) -> PrinterConfig {
        PrinterConfig {
            workspace: tomet_config::WorkspaceConfig {
                ignore: ignore.iter().map(|s| s.to_string()).collect(),
                unswept: unswept.iter().map(|s| s.to_string()).collect(),
                ..Default::default()
            },
            ..PrinterConfig::default()
        }
    }

    #[test]
    fn the_sweep_skips_both_lists_and_references_skip_only_ignore() {
        // The whole point of the split. `unswept` says a path is in the
        // vault and left alone, so a document may name it; `ignore` says
        // it is not the vault's, so a reference to it is broken.
        //
        // While one list served both, `@dir(tests/fixtures)` reported
        // broken against a directory sitting committed in the repository.
        let root = Path::new("/vault");
        let cfg = config(&["vendor"], &["tests/fixtures"]);

        let frozen = Path::new("/vault/tests/fixtures/x.tmt");
        let foreign = Path::new("/vault/vendor/y.tmt");

        assert!(
            is_path_unswept(frozen, Some(root), &cfg),
            "frozen is not swept"
        );
        assert!(
            is_path_unswept(foreign, Some(root), &cfg),
            "foreign is not swept"
        );

        assert!(
            !is_path_ignored(frozen, Some(root), &cfg.workspace.ignore),
            "frozen is still referable"
        );
        assert!(
            is_path_ignored(foreign, Some(root), &cfg.workspace.ignore),
            "foreign is not referable"
        );
    }

    #[test]
    fn files_under_cache_dir_are_excluded_from_scanning() {
        let dir = std::env::temp_dir().join(format!("tm_indexer_cache_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join(".tomet/cache/command")).unwrap();
        std::fs::create_dir_all(dir.join("notes")).unwrap();

        let cached_ctmt = dir.join(".tomet/cache/command/abc123.cache.ctmt");
        let cached_tmt = dir.join(".tomet/cache/stray.tmt");
        let outside_tmt = dir.join("notes/doc.tmt");
        let outside_ctmt = dir.join("notes/data.ctmt");

        std::fs::write(&cached_ctmt, "::kind(cache)\nkey: \"k\"\nvalue: \"v\"\n").unwrap();
        std::fs::write(&cached_tmt, "#[Stray]\n").unwrap();
        std::fs::write(&outside_tmt, "#[Doc]\n").unwrap();
        std::fs::write(&outside_ctmt, "k: v\n").unwrap();

        let mut cfg = PrinterConfig::default();
        cfg.cache.dir = Some(".tomet/cache".to_string());

        assert!(is_path_unswept(&cached_ctmt, Some(&dir), &cfg));
        assert!(is_path_unswept(&cached_tmt, Some(&dir), &cfg));
        assert!(!is_path_unswept(&outside_tmt, Some(&dir), &cfg));
        assert!(!is_path_unswept(&outside_ctmt, Some(&dir), &cfg));

        let collected = collect_tm_and_ctmt_files_with_config(&dir, &cfg, &dir);
        assert_eq!(collected, vec![outside_ctmt.clone(), outside_tmt.clone()]);

        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[cfg(test)]
mod metadata_table_tests {
    use super::*;

    fn fields_of(src: &str) -> BTreeMap<String, Value> {
        let doc = parse_document(src).expect("valid source");
        document_fields(
            &doc,
            Path::new("/vault/docs/guide/cheatsheet.tmt"),
            Path::new("/vault"),
        )
    }

    #[test]
    fn path_is_project_relative_with_forward_slashes() {
        let fields = fields_of("#[ Title ]\n");
        assert_eq!(
            fields.get("path"),
            Some(&Value::Scalar(Scalar::Text(
                "docs/guide/cheatsheet.tmt".to_string()
            )))
        );
        assert_eq!(
            fields.get("filename"),
            Some(&Value::Scalar(Scalar::Text("cheatsheet.tmt".to_string())))
        );
    }

    #[test]
    fn kind_comes_from_the_kind_element() {
        let fields = fields_of("::kind(writ)\n\n#[ Title ]\n");
        assert_eq!(
            fields.get("kind"),
            Some(&Value::Scalar(Scalar::Text("writ".to_string())))
        );
        // No `::kind` means no row entry at all, which is what lets the
        // query pass tell "absent here" from "nobody has this field".
        assert_eq!(fields_of("#[ Title ]\n").get("kind"), None);
    }

    #[test]
    fn a_list_stays_a_list() {
        let fields = fields_of("::meta(tags: (rust, cli))\n\n#[ Title ]\n");
        // Not the display string "[rust, cli]" that `extract_metadata`
        // produces (a search-index rendering, not `.tmt` syntax, so it
        // is unaffected by `(...)` replacing the `[...]` literal) --
        // `contains` has to be able to look inside the real `Value`.
        assert_eq!(
            fields.get("meta.tags"),
            Some(&Value::Tuple(Tuple::from_unnamed([
                Value::Scalar(Scalar::Text("rust".to_string())),
                Value::Scalar(Scalar::Text("cli".to_string())),
            ])))
        );
    }

    #[test]
    fn a_nested_map_is_recorded_at_every_depth() {
        let fields = fields_of("::meta(url: (wiki: \"https://example.test\"))\n\n#[ T ]\n");
        assert!(matches!(fields.get("meta"), Some(Value::Tuple(_))));
        assert!(matches!(fields.get("meta.url"), Some(Value::Tuple(_))));
        assert_eq!(
            fields.get("meta.url.wiki"),
            Some(&Value::Scalar(Scalar::Text(
                "https://example.test".to_string()
            )))
        );
    }
}
