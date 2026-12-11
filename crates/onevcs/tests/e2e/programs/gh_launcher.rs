//! The substituted `gh` on Windows: runs the script of the same name beside this
//! program under `bash`, handing it every argument and stream untouched and answering
//! with its exit status.
//!
//! Compiled by `rustc` at journey time (`tests/e2e/world.rs`), never by cargo, and
//! `std` only for that reason.
//!
//! `bash` is found on the `PATH` this program was handed, set explicitly on the child
//! so that Windows searches it first: left to its own order, Windows looks in its
//! system directory before `PATH`, where `bash` is WSL's launcher rather than the one
//! Git for Windows ships. `MSYS=noglob` stops that `bash`'s runtime expanding an
//! argument such as `repos/*/pulls` against the working directory before the script
//! sees it, and `MSYS_NO_PATHCONV` stops it rewriting an argument that starts with `/`
//! into a Windows path when the script hands it on to `git`.

use std::process::{Command, ExitCode};

fn main() -> ExitCode {
    let launcher = match std::env::current_exe() {
        Ok(launcher) => launcher,
        Err(e) => {
            eprintln!("gh launcher: cannot find itself: {e}");
            return ExitCode::from(127);
        }
    };
    // `bin/gh.exe` runs `bin/gh`, spelled with forward slashes, which every MSYS
    // program reads as the Windows path it is.
    let script = launcher
        .with_extension("")
        .to_string_lossy()
        .replace('\\', "/");
    let status = Command::new("bash")
        .arg(&script)
        .args(std::env::args_os().skip(1))
        .env("PATH", std::env::var_os("PATH").unwrap_or_default())
        .env("MSYS", "noglob")
        .env("MSYS_NO_PATHCONV", "1")
        .status();
    match status {
        Ok(status) => match status.code() {
            Some(code) => ExitCode::from(u8::try_from(code).unwrap_or(1)),
            None => ExitCode::from(1),
        },
        Err(e) => {
            eprintln!("gh launcher: cannot run bash {script}: {e}");
            ExitCode::from(127)
        }
    }
}
