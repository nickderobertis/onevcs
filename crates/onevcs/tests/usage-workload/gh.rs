//! The `gh` the workload times recording against: it answers at once, printing one real
//! request's debug output where it is asked for, and sends nothing.
//!
//! Compiled by `rustc` as the workload runs, never by cargo, and `std` only for that reason.

use std::io::Write;

fn main() {
    if std::env::args().nth(1).as_deref() == Some("auth") {
        println!("gho_stand-in-of-the-workload");
        return;
    }
    if std::env::var("GH_DEBUG").is_ok_and(|setting| setting.contains("api")) {
        let shown = std::env::current_exe()
            .expect("this program")
            .with_file_name("debug");
        let shown = std::fs::read(shown).expect("the debug output beside it");
        std::io::stderr().write_all(&shown).expect("standard error");
    }
    std::io::stdout()
        .write_all(b"[]\n")
        .expect("standard output");
}
