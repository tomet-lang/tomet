use std::path::PathBuf;

use clap::{Args, Parser, Subcommand};

#[derive(Parser)]
#[command(
    name = "tomet",
    version,
    about = "Parse and inspect Tomet (.tmt) files"
)]
pub struct Cli {
    #[command(subcommand)]
    pub command: Command,
}

/// What the six conversion commands read and where they write: the same for
/// all of them (`commands::convert` is the engine).
#[derive(Args)]
pub struct ConvertArgs {
    /// The document to convert: a file, a directory of them, or `-` for
    /// standard input.
    pub path: PathBuf,
    /// Write to this path instead of stdout: a file, or a directory (a
    /// file gets one named after it; a directory is written into, with its
    /// sub-directories kept).
    #[arg(short, long, conflicts_with = "in_place")]
    pub out: Option<PathBuf>,
    /// Write next to each source, with the new extension.
    #[arg(short = 'i', long, alias = "write")]
    pub in_place: bool,
    /// Dry-run mode: convert and validate in memory without writing files.
    #[arg(long)]
    pub dry_run: bool,
}

#[derive(Subcommand)]
pub enum Command {
    /// Check a `.tmt` file, or every one under a directory, and report
    /// whether it is valid: it parses, and every element it writes exists
    /// in a namespace the document has in scope.
    ///
    /// A `.ctmt` file is a standalone cotomet file and is swept with them: it
    /// is valid when it parses and is a map of `key: value` entries.
    ///
    /// A directory is swept the way `format --check` and `check-links`
    /// sweep one -- through the workspace index, so `workspace.ignore`
    /// applies and hidden files like `.writ.tmt` are included. One
    /// unreadable file does not stop the sweep; the run exits non-zero at
    /// the end.
    Check {
        /// File or directory to check (defaults to ".").
        #[arg(default_value = ".")]
        path: PathBuf,
        /// Parse as a data-only document (key: value / seq / scalar)
        /// instead of the full document grammar. One file only -- a
        /// directory of data-only documents is not a thing this has met.
        #[arg(long)]
        data: bool,
        /// Do not print "OK" when parse succeeds.
        #[arg(short, long)]
        quiet: bool,
        /// Output parse diagnostic error as JSON format.
        #[arg(long)]
        json: bool,
    },
    /// Print statistics for a `.tmt` file, or every one under a directory:
    /// how many characters, elements, links and headings it holds.
    ///
    /// Characters are the prose a reader sees -- text inside `[...]`,
    /// headings included, whitespace and code block bodies left out.
    /// `(args)` and `{value}` are data and are not counted. Elements are
    /// split by sigil (named, `$`, `^`, and list items) and the named ones
    /// by name. Links are the ones `check-links` looks at. A directory is
    /// swept the way `check` sweeps one, and an unreadable file does not stop
    /// the sweep; the run exits non-zero at the end.
    Stats {
        /// File or directory to measure (defaults to ".").
        #[arg(default_value = ".")]
        path: PathBuf,
        /// Print the statistics as JSON instead of human-readable text.
        #[arg(long)]
        json: bool,
    },
    /// Check every `@file`, `@dir`, `@embed` and `@link` in a document, or in
    /// every document under a directory, for a local target that does not
    /// exist.
    ///
    /// What it learns about a document is kept in an SQLite cache in the
    /// user's cache directory (`~/.cache/tomet/` on Unix), never inside the
    /// vault, so checking a large vault again does not parse what has not
    /// changed. Exits 1 if a link is broken or a document could not be read.
    CheckLinks {
        /// File or directory to check (defaults to ".").
        #[arg(default_value = ".")]
        path: PathBuf,
        /// Print the report as JSON instead of human-readable text.
        #[arg(long)]
        json: bool,
    },
    /// Parse a file and pretty-print the resulting AST.
    Ast {
        file: PathBuf,
        #[arg(long)]
        data: bool,
    },
    /// Parse a data file into a generic value, then render it back out
    /// through `cotomet` and reparse that -- confirms the
    /// save/load round trip is lossless.
    Roundtrip { file: PathBuf },
    /// Convert a `.tmt` file to HTML: a standalone page, or just the
    /// rendered body with `--body`.
    Html {
        #[command(flatten)]
        io: ConvertArgs,
        /// Number headings sequentially by nesting level (1, 1.1, 1.2, 2,
        /// ...) instead of the plain, unnumbered default.
        #[arg(long)]
        advanced: bool,
        /// `<html lang="...">` for the page shell. Without it, the page has no `lang`.
        #[arg(long)]
        lang: Option<String>,
        /// Emit just the rendered body, with no `<html>`/`<head>` shell,
        /// for templating into a page of your own. `--lang` has no effect
        /// alongside this, since the shell is what carries it.
        #[arg(long)]
        body: bool,
    },
    /// Convert a `.tmt` file to CommonMark. Lossy for constructs with no
    /// Markdown equivalent (`@links(){}`, and any `@T` element the importer
    /// never produces); `tomet-markdown`'s module docs list what falls
    /// back to HTML passthrough.
    ToMd {
        #[command(flatten)]
        io: ConvertArgs,
    },
    /// Convert a `.tmt` file to Typst markup source. Lossy for constructs
    /// with no Typst equivalent -- see `tomet-convert-typst`'s crate doc.
    ToTypst {
        #[command(flatten)]
        io: ConvertArgs,
    },
    /// Convert a `.tmt` file to Pandoc's JSON AST, which `pandoc -f json`
    /// reads -- the bridge to every format Pandoc writes (docx, LaTeX,
    /// EPUB, org, ...). Pass `-` to read the `.tmt` from stdin.
    ToPandoc {
        #[command(flatten)]
        io: ConvertArgs,
    },
    /// Convert Pandoc's JSON AST (`pandoc -t json <file>`) to Tomet
    /// (.tmt) -- the bridge from every format Pandoc reads. Pass `-` to
    /// read the JSON from stdin, which is the usual way:
    /// `pandoc -t json x.docx | tomet from-pandoc -`. Not for a directory:
    /// Pandoc's JSON is one document.
    FromPandoc {
        #[command(flatten)]
        io: ConvertArgs,
        /// Remove the original file after conversion (only with --in-place or --out).
        #[arg(long)]
        remove_original: bool,
    },
    /// Convert CommonMark Markdown (.md) to Tomet (.tmt).
    FromMd {
        #[command(flatten)]
        io: ConvertArgs,
        /// Remove original `.md` file(s) after conversion (only with --in-place or --out).
        #[arg(long)]
        remove_original: bool,
    },
    /// Make a `.tmt` file standalone, so it can be taken out of its vault.
    ///
    /// What the file takes from its vault is dealt with: a macro or variable
    /// the vault defines is written into the file, and what depends on where
    /// the file sits or on other files (`$(self::path)`, `$include(...)`,
    /// `{$ vault... }`) is replaced by the value it has there. The result
    /// declares `::profile(standalone)`.
    ///
    /// The file is printed to standard output, or written to `--out`; what was
    /// done is reported on standard error, and the command fails if something
    /// is left that the file still takes from outside (a vocabulary, an
    /// `@term`, or a metadata field unless `--freeze-fields`). There is no
    /// `--in-place`: replacing an expression by its value in the original
    /// would take it out of the file in the vault.
    Standalone {
        /// The file to take out of its vault.
        file: PathBuf,
        /// Write to this path instead of stdout: a file, or a directory (the
        /// file keeps its name there).
        #[arg(short, long)]
        out: Option<PathBuf>,
        /// Also replace `$(self::meta.x)` by its value. Without it the
        /// expression is left, because a file cannot hold the vault's
        /// `::field` that give a metadata field its type.
        #[arg(long)]
        freeze_fields: bool,
    },
    /// Normalize a `.tmt` or `.ctmt` file's whitespace (line endings, trailing
    /// whitespace, blank lines, final newline). A directory formats every
    /// `.tmt` and `.ctmt` file found under it (same file discovery as
    /// `check`: honors `.gitignore` and the project config's `ignore_files`).
    /// Inside a `.ctmt`, a quoted string is left exactly as written, and a
    /// `.ctmt` that does not parse is left alone. A file named explicitly is held to the same rule: one
    /// the config excludes (`workspace.ignore`/`workspace.unswept`, e.g. the
    /// frozen test corpus) is skipped with a warning unless `--force` is
    /// given. Prints to stdout by default; see `--in-place`/`--check`.
    Format {
        /// Target file(s) or directory/directories to format.
        #[arg(required = true)]
        paths: Vec<PathBuf>,
        /// Overwrite the file(s) in place instead of printing to stdout.
        #[arg(short = 'i', long, alias = "write")]
        in_place: bool,
        /// Exit with a nonzero status if any file isn't already
        /// formatted, without writing or printing anything.
        #[arg(long, conflicts_with = "in_place")]
        check: bool,
        /// Format files and directories the project config excludes
        /// (`workspace.ignore`, `workspace.unswept`) as well. `.gitignore`
        /// still applies.
        #[arg(long)]
        force: bool,
    },

    /// Generate automated reference specifications: `cli` and `config` in `.tmt` format, `schema`,
    /// the JSON Schemas of the AST and of what the bindings hand out, and `typescript`, their TypeScript declarations.
    ///
    /// The target defaults to `cli` when omitted. With `--all`, writes both `cli.tmt`
    /// and `config.tmt` into the directory specified by `--out`; `schema` and `typescript` are not part of
    /// `--all`: `schema` writes `ast.schema.json`, `plain.schema.json` and `binding.schema.json` into the
    /// directory given to `--out`, `typescript` writes `ast.d.ts` and `binding.d.ts` there. With `--check`, exits non-zero if target files on disk disagree with
    /// newly generated output.
    Spec {
        /// Specification target to generate (`cli` | `config` | `schema` | `typescript`).
        #[arg(value_name = "TARGET")]
        target: Option<crate::commands::spec::SpecTarget>,
        /// Generate every `.tmt` specification target (`cli`, `config`). Requires `--out <DIR>`.
        #[arg(long, conflicts_with = "target", requires = "out")]
        all: bool,
        /// Write to this file or directory instead of stdout.
        #[arg(short, long)]
        out: Option<PathBuf>,
        /// Fail if output files are missing or out of date, without writing.
        #[arg(long, requires = "out")]
        check: bool,
    },

    /// Export a `.tmt` document or directory of documents based on `::config` settings or CLI overrides.
    Export {
        /// Target file or directory path (defaults to current directory ".").
        #[arg(default_value = ".")]
        path: PathBuf,
        /// Target format (`commonmark` | `html` | `all`). Overrides ::config.
        #[arg(short = 't', long)]
        r#type: Option<String>,
        /// Output destination file or directory path. Overrides ::config.
        #[arg(short, long)]
        out: Option<PathBuf>,
        /// Number headings sequentially by nesting level for HTML export.
        #[arg(long)]
        advanced: bool,
        /// Compare each declared output against what the source renders to
        /// now, without writing anything. Exits non-zero if any differ or
        /// are missing -- a generated file that disagrees with its source
        /// is a failure with a mechanical fix.
        #[arg(long)]
        check: bool,
    },

    /// Refactor .tmt file(s) across a workspace (URL macros, ::meta.type -> ::kind, ::meta.id -> ::id).
    Refactor {
        /// Target file or directory path (defaults to current directory ".").
        #[arg(default_value = ".")]
        path: PathBuf,
        /// Write modified files in place.
        #[arg(short = 'i', long, alias = "write")]
        in_place: bool,
        /// Only rewrite URLs matching macros.
        #[arg(long)]
        url_macros: bool,
        /// Only promote ::meta.type to ::kind.
        #[arg(long)]
        meta_kind: bool,
        /// Only promote ::meta.id to ::id.
        #[arg(long)]
        meta_id: bool,
        /// Check/dry-run mode without modifying files (exits non-zero if changes are needed).
        #[arg(long, conflicts_with = "in_place")]
        check: bool,
        /// Refactor files and directories the project config excludes
        /// (`workspace.ignore`, `workspace.unswept`) as well. Without it, a
        /// file named explicitly that the config excludes is skipped with a
        /// warning, as it would be in a directory sweep.
        #[arg(long)]
        force: bool,
    },
    /// Create a new .tmt document from a blueprint.
    New {
        /// Target file path to create (defaults to "document.tmt" if omitted when --list is not used).
        #[arg(default_value = "document.tmt")]
        path: PathBuf,
        /// Blueprint name, as the blueprint gives it in `::blueprint(...)`
        /// (e.g. "daily-note", "rfc"). Resolved among the blueprints the
        /// vault declares in `blueprints`, never searched for on disk.
        #[arg(short, long)]
        blueprint: Option<String>,
        /// List the blueprints this vault declares instead of creating a file.
        #[arg(short, long)]
        list: bool,
        /// Overwrite target file if it already exists.
        #[arg(short = 'f', long)]
        force: bool,
        /// Pass custom variable as `key=value`. Can be specified multiple times.
        #[arg(long = "var", value_parser = parse_key_val)]
        vars: Vec<(String, String)>,
    },
    /// Apply a blueprint to existing .tmt document(s).
    Apply {
        /// Target file(s) or director(y/ies) to apply to.
        #[arg(required = true)]
        paths: Vec<PathBuf>,
        /// Blueprint name to apply (defaults to the document's `::kind`).
        #[arg(short, long, visible_alias = "kind")]
        blueprint: Option<String>,
        /// Dry-run mode without modifying files on disk.
        #[arg(long)]
        dry_run: bool,
        /// Pass custom variable as `key=value`. Can be specified multiple times.
        #[arg(long = "var", value_parser = parse_key_val)]
        vars: Vec<(String, String)>,
    },
}

fn parse_key_val(s: &str) -> Result<(String, String), String> {
    let pos = s
        .find('=')
        .ok_or_else(|| format!("invalid KEY=value: no `=` found in `{s}`"))?;
    Ok((s[..pos].to_string(), s[pos + 1..].to_string()))
}
