//! A read that meets a repository's checkouts held by another process.

use std::io::{BufRead as _, BufReader, Read as _};
use std::process::Stdio;

use crate::support::{said, Host};

#[test]
fn a_read_held_up_says_which_repository_it_waits_for_and_then_answers() {
    let host = Host::small();
    let branch = &host.history.undecided[0];
    let args = ["status", branch.branch.as_str(), "--json"];
    let ordinary = said(&mut host.onevcs(host.home(), &args));
    let workspaces = host.home().join("workspaces");
    let held: Vec<std::fs::File> = std::fs::read_dir(workspaces)
        .expect("the identities' directories")
        .map(|entry| entry.expect("an identity").path().join("onevcs-reads.lock"))
        .filter(|lease| lease.is_file())
        // The one repository, of every one this read looked in.
        .filter(|lease| lease.to_string_lossy().contains("synthetic-r0"))
        .map(|lease| {
            let lease = std::fs::File::options()
                .write(true)
                .open(lease)
                .expect("the lease");
            fs4::fs_std::FileExt::lock_exclusive(&lease).expect("the lease held");
            lease
        })
        .collect();
    assert_eq!(held.len(), 1, "the premise: the repository's lease is held");

    let mut reading = host
        .onevcs(host.home(), &args)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("onevcs runs");
    let mut stderr = BufReader::new(reading.stderr.take().expect("its standard error"));
    let mut waiting = String::new();
    stderr.read_line(&mut waiting).expect("what it says");
    assert!(
        waiting.contains(&format!("waiting to read {}", branch.repository)),
        "it names the repository: {waiting:?}"
    );
    assert!(waiting.contains("another process"), "and why: {waiting:?}");
    assert!(
        reading.try_wait().expect("its state").is_none(),
        "it said so while it still waits"
    );

    drop(held);
    let mut answered = String::new();
    let mut stdout = reading.stdout.take().expect("its answer");
    stdout.read_to_string(&mut answered).expect("its answer");
    assert!(reading.wait().expect("it ends").success());
    assert_eq!(answered, ordinary, "the ordinary answer");
}
