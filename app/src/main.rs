//! Command-line interface and developer tools for the Tomet toolchain.
//!
//! =[ Overview ]
//!
//! Provides the `tomet` command-line executable, orchestrating parser, resolver,
//! validator and formatter components for `.tmt` document processing.
//!
//! =[ Subcommands ]
//!
//! - (Inspection & Validation) `check`, `check-links`, `ast`, `roundtrip`, and `stats`.
//! - (Transformation & Formatting) `format`, `refactor` and `standalone`.
//! - (Authoring) `new`.
//! - (Documentation) `spec`.
//!
//! Converting a document to or from another format, and writing what its `::export`
//! declares, is `tomet-convert`'s.
//!
//! The project-level commands -- `serve` and `tui` -- are `sisho`'s: they
//! follow a vault's screens rather than a document alone, as `cargo` does for
//! the language `rustc` compiles. `sisho tomet <command>` reaches the commands
//! above from there.

#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;

mod cli;
mod commands;
mod util;

use std::process::ExitCode;

use clap::Parser;

use cli::{Cli, Command};
use commands::ast::ast;
use commands::check::check;
use commands::check_links::check_links_cmd;
use commands::format::format_cmd;
use commands::refactor::refactor_cmd;
use commands::roundtrip::roundtrip;
use commands::stats::stats_cmd;

fn main() -> ExitCode {
    // SAFETY: first thing in `main`, before any other descriptor is opened or
    // any other thread is started.
    if let Err(err) = unsafe { jobserver_pool::init_from_env(None) } {
        eprintln!(
            "warning: no jobserver could be set up, so files are handled one at a time: {err}"
        );
    }

    let cli = Cli::parse();

    let result = match &cli.command {
        Command::Check {
            path,
            data,
            quiet,
            json,
        } => check(path, *data, *quiet, *json),
        Command::CheckLinks { path, json } => check_links_cmd(path, *json),
        Command::Ast { file, data } => ast(file, *data),
        Command::Roundtrip { file } => roundtrip(file),
        Command::Format {
            paths,
            in_place,
            check,
            force,
        } => format_cmd(paths, *in_place, *check, *force),
        Command::Spec {
            target,
            all,
            out,
            check,
        } => commands::spec::spec_cmd(*target, *all, out.as_deref(), *check),
        Command::Refactor {
            path,
            in_place,
            url_macros,
            meta_kind,
            meta_id,
            check,
            force,
        } => refactor_cmd(
            path,
            *in_place,
            *url_macros,
            *meta_kind,
            *meta_id,
            *check,
            *force,
        ),
        Command::New {
            path,
            blueprint,
            list,
            force,
            vars,
        } => commands::new::new_cmd(path, blueprint.as_deref(), *list, *force, vars),
        Command::Apply {
            paths,
            blueprint,
            dry_run,
            vars,
        } => commands::apply::apply_cmd(paths, blueprint.as_deref(), *dry_run, vars),
        Command::Standalone {
            file,
            out,
            freeze_fields,
        } => commands::standalone::run(file, out.as_deref(), *freeze_fields),
        Command::Stats { path, json } => stats_cmd(path, *json),
    };

    match result {
        Ok(()) => ExitCode::SUCCESS,
        // A reader that went away early (`| head`) is not a failure to report.
        Err(e) if is_broken_pipe(&e) => ExitCode::from(BROKEN_PIPE),
        Err(e) => {
            eprintln!("{e}");
            ExitCode::FAILURE
        }
    }
}

/// The exit code of a command whose reader closed the pipe: 128 plus SIGPIPE.
const BROKEN_PIPE: u8 = 141;

fn is_broken_pipe(error: &anyhow::Error) -> bool {
    error.chain().any(|cause| {
        cause
            .downcast_ref::<std::io::Error>()
            .is_some_and(|io| io.kind() == std::io::ErrorKind::BrokenPipe)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_closed_pipe_is_found_under_the_context_around_it() {
        let closed = std::io::Error::from(std::io::ErrorKind::BrokenPipe);
        let error = anyhow::Error::new(closed).context("writing the report");
        assert!(is_broken_pipe(&error));
    }

    #[test]
    fn any_other_error_is_reported() {
        let denied = std::io::Error::from(std::io::ErrorKind::PermissionDenied);
        assert!(!is_broken_pipe(&anyhow::Error::new(denied)));
        assert!(!is_broken_pipe(&anyhow::anyhow!("check failed")));
    }
}
