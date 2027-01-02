//! Which streams a read opens, and how often.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::{json, Value};

use crate::support::{said, settle, traced, Host};

/// The identity each stream's events are labelled with.
fn identities(host: &Host) -> BTreeMap<String, String> {
    std::fs::read_dir(host.home().join("streams"))
        .expect("the streams")
        .map(|entry| {
            let path = entry.expect("a stream").path();
            let text = std::fs::read_to_string(&path).expect("a stream");
            let first: Value =
                serde_json::from_str(text.lines().next().expect("a line")).expect("JSON");
            let token = path
                .file_stem()
                .expect("a name")
                .to_string_lossy()
                .into_owned();
            let identity = first["labels"]["identity"].as_str().expect("an identity");
            (token, identity.to_owned())
        })
        .collect()
}

/// Every undecided branch, asked in pieces as a host listing asks: several times of each
/// repository, each time about a few of its branches.
fn landings(host: &Host) -> Vec<Value> {
    let mut asks = Vec::new();
    for branch in &host.history.undecided {
        asks.push(json!(["landings", branch.repository, branch.branch]));
    }
    asks
}

#[test]
fn a_process_asking_many_landings_opens_no_unchanged_stream_twice() {
    let host = Host::small();
    settle();
    let asks = landings(&host);
    let twice: Value = asks.iter().chain(&asks).cloned().collect();
    // With nothing kept, every stream is read once; with the index on disk, only the ones
    // the answer comes from.
    for (kept, at_most) in [("nothing kept", usize::MAX), ("the index kept", asks.len())] {
        let read = traced(&host.asks(host.home(), &twice));
        let streams = read.streams(host.home());
        let most = streams.values().max().copied().unwrap_or_default();
        assert_eq!(most, 1, "{kept}: {streams:?}");
        assert!(
            (asks.len()..=at_most.max(asks.len())).contains(&streams.len()),
            "{kept}: {} streams opened",
            streams.len()
        );
    }

    // And as a driver follows each of them: the landing read inside `EventStream::read`
    // opens the same streams once more at no poll. What the caller's own cursor opens to
    // hand a stream's events over is that stream's, once, and is no landing read.
    let follow = |polls: usize| -> Value {
        let followed = host
            .history
            .undecided
            .iter()
            .map(|branch| json!(["events", branch.session, polls.to_string()]));
        asks.iter().cloned().chain(followed).collect()
    };
    let once = traced(&host.asks(host.home(), &follow(1))).streams(host.home());
    let polled = traced(&host.asks(host.home(), &follow(6))).streams(host.home());
    assert_eq!(once, polled, "five more polls open nothing");
    let followed: BTreeSet<&str> = host
        .history
        .undecided
        .iter()
        .map(|branch| branch.session.as_str())
        .collect();
    for (token, times) in &polled {
        if !followed.contains(token.as_str()) {
            assert_eq!(*times, 1, "{token}: opened once, whoever is followed");
        }
    }
    // The same landings, asked without following: the cursors are the whole difference.
    let asked_alone = traced(&host.asks(host.home(), &json!(asks))).streams(host.home());
    for token in &followed {
        assert_eq!(asked_alone[*token], 1, "{token}: one landing read");
    }
}

#[test]
fn the_holders_of_a_repository_are_every_streams_answer_from_its_own_streams() {
    let host = Host::small();
    settle();
    // The index a launch finds on disk.
    said(&mut host.asks(host.home(), &json!(landings(&host))));
    let identities = identities(&host);
    std::env::set_var("HOME", &host.root);
    for repository in ["github.com/synthetic/r0", "github.com/synthetic/r2"] {
        let read = traced(&host.asks(host.home(), &json!([["holders", repository]])));
        let opened = read.streams(host.home());
        let undecided = host.undecided(repository).len();
        // `r2` has no session record, so no stream can decide anything about one.
        assert_eq!(
            opened.is_empty(),
            undecided == 0,
            "{repository}: {opened:?}"
        );
        for (token, times) in &opened {
            assert_eq!(identities[token], *repository, "{token} is about another");
            assert_eq!(*times, 1, "{token}");
        }
        // Against every stream of a host that kept nothing, each record proved alone.
        std::env::set_var("ONEVCS_HOME", host.without_its_caches());
        let proved = onevcs::testing::holders_proved_alone(repository).expect("the holders");
        let holders: Value = serde_json::from_str(&read.said).expect("the holders");
        assert_eq!(
            holders,
            serde_json::to_value(proved).expect("json"),
            "{repository}"
        );
        assert!(
            holders.as_array().expect("a list").len() >= undecided,
            "{repository}: every undecided session holds it: {holders}"
        );
    }
}

/// Leave an open session in `r0` whose command has exited, with work nobody published: what
/// asks the process table once more for a record, as its branch's holder.
fn leaves_an_open_session(host: &Host) {
    let mut opening = host.onevcs(
        host.home(),
        &["session", "open", "r0", "--branch", "work/open"],
    );
    opening.env("GIT_CONFIG_GLOBAL", &host.history.git_config);
    said(&mut opening);
    let record = std::fs::read_dir(host.home().join("sessions"))
        .expect("the records")
        .map(|entry| std::fs::read(entry.expect("a record").path()).expect("a record"))
        .map(|record| serde_json::from_slice::<Value>(&record).expect("JSON"))
        .find(|record| record["state"] == "open")
        .expect("the open session's record");
    let worktree = std::path::PathBuf::from(record["worktree"].as_str().expect("a worktree"));
    std::fs::write(worktree.join("work.txt"), "work\n").expect("work");
    host.git(&worktree, &["add", "-A"]);
    host.git(&worktree, &["commit", "-q", "-m", "feat: work"]);
}

#[test]
fn the_holders_come_from_one_reading_of_the_host_however_many_repositories_are_named() {
    let host = Host::small();
    leaves_an_open_session(&host);
    let repositories = [0, 1, 2].map(|at| format!("github.com/synthetic/r{at}"));
    let [first, second, third] = &repositories;
    let of_three = json!([["holders-of", first, second, third]]);
    let of_one = json!([["holders", first]]);
    settle();
    // The index a launch finds on disk.
    let answered = said(&mut host.asks(host.home(), &of_three));
    let answered: Vec<Vec<Value>> = serde_json::from_str(&answered).expect("the holders");
    assert!(
        answered[0].len() > 2 && answered[1].len() > 2,
        "the premise: several records without an owner in each: {answered:?}"
    );
    assert!(
        answered[0].iter().any(|held| held["state"] == "open"),
        "the premise: the open session is one: {answered:?}"
    );

    let sessions = host.home().join("sessions");
    let index = host.home().join("cache/recoverable/v1/streams-stamps.json");
    for question in [of_one, of_three] {
        let read = traced(&host.asks(host.home(), &question));
        for once in ["/proc".into(), sessions.clone(), index.clone()] {
            let times = read.opens.get(&*once.to_string_lossy());
            assert_eq!(times, Some(&1), "{}: {question}", once.display());
        }
        for (path, times) in &read.opens {
            let recorded = std::path::Path::new(path).starts_with(&sessions);
            assert!(
                !recorded || *times == 1,
                "{path}: {times} times: {question}"
            );
        }
        for (token, times) in read.streams(host.home()) {
            assert_eq!(times, 1, "{token}: {question}");
        }
    }
}
