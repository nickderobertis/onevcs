//! One process asks the same landings again after each thing another process can do to the
//! streams, and answers as a process that has read nothing does.

use onevcs::EventKind;
use serde_json::{json, Value};

use crate::support::{said, settle, Host};

/// What this process says of each branch, as the asking program prints it.
fn here(asked: &[(&str, Vec<&str>)]) -> String {
    let mut out = String::new();
    for (repository, branches) in asked {
        let landed = onevcs::landing_statuses(branches, repository).expect("a landing read");
        for (branch, landed) in branches.iter().zip(landed) {
            out.push_str(&format!("{repository} {branch} {landed:?}\n"));
        }
    }
    out
}

fn questions(asked: &[(&str, Vec<&str>)]) -> Value {
    asked
        .iter()
        .map(|(repository, branches)| {
            let mut question = vec!["landings", repository];
            question.extend(branches);
            json!(question)
        })
        .collect()
}

#[test]
fn a_landing_asked_again_is_what_a_fresh_process_answers_after_every_write_of_another() {
    let host = Host::small();
    std::env::set_var("ONEVCS_HOME", host.home());
    std::env::set_var("HOME", &host.root);
    let (first, second) = ("github.com/synthetic/r0", "github.com/synthetic/r1");
    let own = host.undecided(first);
    // The branch put on its base, and the event that says so.
    let landing = |branch: &str| {
        let sha = host.squashes(first, branch);
        let landed = json!({"identity": first, "sha": sha});
        (EventKind::MergeCompleted, landed)
    };

    // One branch name in both repositories, and one stream of it, as an earlier build's
    // `publish-branch` left: it names the other repository first.
    let shared = "work/shared";
    for repository in [first, second] {
        let tip = &host.undecided(repository)[0].head;
        host.git(&host.checkout(repository), &["branch", shared, tip]);
    }
    let keyed = "publish-branch-work-shared";
    let pushed = json!({"branch": shared, "remote": "origin", "accepted": true});
    host.records(keyed, second, &[(EventKind::Push, pushed)]);

    let mut names: Vec<&str> = own.iter().map(|branch| branch.branch.as_str()).collect();
    names.push(shared);
    let elsewhere: Vec<&str> = host
        .undecided(second)
        .iter()
        .map(|b| b.branch.as_str())
        .collect();
    let asked = [(first, names), (second, elsewhere)];
    let questions = questions(&asked);

    let mut landed: Vec<&str> = Vec::new();
    let holds = |step: &str, landed: &[&str]| {
        let again = here(&asked);
        let fresh = said(&mut host.asks(host.home(), &questions));
        assert_eq!(again, fresh, "{step}: against a fresh process");
        let bare = said(&mut host.asks(&host.without_its_caches(), &questions));
        assert_eq!(again, bare, "{step}: against one with nothing kept");
        for line in again.lines() {
            let branch = line.split(' ').nth(1).expect("a branch");
            let proved = line.starts_with(first) && landed.contains(&branch);
            assert_eq!(line.contains("(Yes {"), proved, "{step}: {line}");
        }
    };

    // Every write is made twice over: to streams just written, whose times a later write
    // could share, and to ones old enough that what was read of them is kept.
    for (round, settled) in [(0, false), (1, true)] {
        if settled {
            settle();
        }
        let at = |nth: usize| own[round * 3 + nth];
        holds("before", &landed);

        host.records(&at(0).session, first, &[landing(&at(0).branch)]);
        landed.push(&at(0).branch);
        holds("a landing appended to a stream already read", &landed);

        let line = host.lines(&at(1).session, first, &[landing(&at(1).branch)]);
        let (begun, rest) = line.split_at(line.len() / 2);
        host.appends(&at(1).session, begun);
        holds("a last line torn", &landed);
        if settled {
            settle();
            holds("the torn line left to settle", &landed);
        }
        host.appends(&at(1).session, rest);
        landed.push(&at(1).branch);
        holds("the torn line completed", &landed);

        let late = format!("s-late{round}");
        let probed = json!({"identity": first, "target": "crate", "outcome": "released"});
        host.records(&late, first, &[(EventKind::ReleaseProbed, probed)]);
        holds("a stream added that names no branch", &landed);

        let text = host.same_size(
            &at(2).session,
            first,
            &[
                (
                    EventKind::Push,
                    json!({"branch": at(2).branch, "remote": "origin"}),
                ),
                landing(&at(2).branch),
            ],
        );
        host.replaces(&at(2).session, &text);
        landed.push(&at(2).branch);
        holds("a stream replaced by one of its size and time", &landed);

        if round == 0 {
            host.records(keyed, first, &[landing(shared)]);
            landed.push(shared);
            holds("a landing on a stream two repositories share", &landed);
        }
    }

    // The branch a stream names late is cut and landed by that stream alone.
    for late in ["s-late0", "s-late1"] {
        let branch = format!("work/{late}");
        host.git(&host.checkout(first), &["branch", &branch, &own[0].head]);
        let reference = [branch.as_str()];
        let ask = || {
            format!(
                "{:?}",
                onevcs::landing_statuses(&reference, first).expect("a read")
            )
        };
        assert!(!ask().contains("Yes {"), "{late}: nothing has landed it");
        let named = json!({"branch": branch, "remote": "origin", "accepted": true});
        host.records(late, first, &[(EventKind::Push, named), landing(&branch)]);
        assert!(
            ask().contains("Yes {"),
            "{late}: named late, and landed: {}",
            ask()
        );
        settle();
    }

    // And a stream that was not there at the last ask.
    let branch = "work/added";
    host.git(&host.checkout(first), &["branch", branch, &own[0].head]);
    let ask = || {
        format!(
            "{:?}",
            onevcs::landing_statuses(&[branch], first).expect("a read")
        )
    };
    assert!(!ask().contains("Yes {"));
    let named = json!({"branch": branch, "remote": "origin", "accepted": true});
    host.records(
        "s-added",
        first,
        &[(EventKind::Push, named), landing(branch)],
    );
    assert!(ask().contains("Yes {"), "a stream added: {}", ask());
}
