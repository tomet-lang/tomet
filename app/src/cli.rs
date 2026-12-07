use std::path::PathBuf;

use clap::{Parser, Subcommand};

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

#[derive(Subcommand)]
pub enum Command {
    /// Check a `.tmt` file, or every one under a directory, and report
    /// whether it is valid: it parses, and every element it writes exists
    /// in a namespace the document has in scope.
    ///
    /// A `.ctmt` file is a standalone cotomet file and is swept with them: it
    /// is valid when it parses as a cotomet map (`key: value` entries and
    /// `name { ... }` scopes) and passes header, blueprint, and expression checks.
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
        /// Parse as a data-only document (key: value / name { ... } scope / seq / scalar)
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
    /// Format a `.tmt` or `.ctmt` file's whitespace (line endings, trailing
    /// whitespace, blank lines, final newline) and configured layout rules.
    /// A directory formats every `.tmt` and `.ctmt` file found under it (same
    /// file discovery as `check`: honors `.gitignore` and the project config's
    /// `workspace.ignore` / `workspace.unswept`). Inside a `.ctmt`, configured
    /// `::meta` layout, `tuple.multiline_comma`, and `tuple.align_values` apply
    /// across root entries, tuples, and scopes while comments and quoted
    /// strings are left as written; a `.ctmt` that does not parse is left
    /// alone. A file named explicitly is held to the same rule: one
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
