//! The `onevcs` binary.
//!
//! It parses the command surface `docs/contract.md` declares — so a malformed
//! invocation fails at the boundary with clap's usage error, exit code 2 — and
//! then hands the parsed command to the library, which owns what each one does.
//! One path, so a journey that drives this binary and a caller that embeds the
//! crate cannot disagree about an exit code.

use std::process::ExitCode;

use clap::Parser;
use onevcs::cli::{Cli, Command, GhArgs};

fn main() -> ExitCode {
    let code = onevcs::run(&parsed());
    onevcs::spike::flush();
    ExitCode::from(code)
}

/// The command line, read by clap but for what follows `gh`: those arguments are the GitHub
/// CLI's, and clap takes a leading `--` among them for its own.
fn parsed() -> Cli {
    let mut arguments = std::env::args_os().skip(1);
    if arguments.next().is_some_and(|command| command == "gh") {
        return Cli {
            command: Command::Gh(GhArgs {
                arguments: arguments.collect(),
            }),
        };
    }
    Cli::parse()
}
