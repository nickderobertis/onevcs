//! The local stand-in for gh: prints one real request's `GH_DEBUG=api` lines (captured
//! from gh 2.100.0's `gh api rate_limit`) to stderr when asked for debug output, a small
//! body to stdout, and exits 0. It makes no request.
use std::io::Write;

const DEBUG: &str = include_str!("../../fixtures/one-request.stderr");

fn main() {
    // GHSTAND_FIXTURE replays a captured stderr file instead (offline parser checks).
    if let Some(path) = std::env::var_os("GHSTAND_FIXTURE") {
        let _ = std::io::stderr().lock().write_all(&std::fs::read(path).unwrap_or_default());
    } else if std::env::var("GH_DEBUG").map(|v| v.contains("api")).unwrap_or(false) {
        let _ = std::io::stderr().lock().write_all(DEBUG.as_bytes());
    }
    let _ = std::io::stdout().lock().write_all(b"{\"ok\":true}\n");
}
