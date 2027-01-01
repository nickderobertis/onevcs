//! A question by a change request's address or a landed commit, after another process
//! recorded either on a stream already read, and after the file that answers it is lost.

use onevcs::EventKind;
use serde_json::{json, Value};

use crate::support::{settle, Host};

/// What the question is about: the work, where it stands, and what says so.
fn answer(report: &Value) -> Value {
    json!({
        "repository": report["identity"]["key"],
        "branch": report["branch"]["name"],
        "state": report["publication"]["state"],
        "landed": report["publication"]["landed"],
        "change_url": report["publication"]["change_url"],
    })
}

/// `onevcs status` of each address and commit, each held to what the same command answers
/// over a copy of the state root with every file it keeps deleted.
fn holds(host: &Host, step: &str, asked: &[(&str, &str, &str, &str)]) {
    let bare = host.without_its_caches();
    for (reference, repository, branch, state) in asked {
        let here = host.json(host.home(), &["status", reference]);
        let without = host.json(&bare, &["status", reference]);
        assert_eq!(answer(&here), answer(&without), "{step}: {reference}");
        assert_eq!(here, without, "{step}: {reference}, whole");
        assert_eq!(here["identity"]["key"], *repository, "{step}: {reference}");
        assert_eq!(here["branch"]["name"], *branch, "{step}: {reference}");
        assert_eq!(here["publication"]["state"], *state, "{step}: {reference}");
    }
}

#[test]
fn an_address_or_a_landed_commit_recorded_later_answers_as_a_host_that_kept_nothing() {
    let host = Host::small();
    let kept = host
        .home()
        .join("cache/recoverable/v1/streams-addresses.json");
    let repository = "github.com/synthetic/r0";
    let work = host.undecided(repository);
    let (proposed, merged, replaced) = (work[0], work[1], work[2]);
    let url = |number: usize| format!("https://{repository}/pull/{number}");
    let opened = |number: usize, branch: &str| {
        let id = number.to_string();
        let url = url(number);
        (
            EventKind::ChangeOpened,
            json!({"url": url, "host": "github", "id": id, "base": "main", "branch": branch}),
        )
    };
    let landed = |sha: &str| {
        (
            EventKind::MergeCompleted,
            json!({"identity": repository, "sha": sha}),
        )
    };

    // Filled from every stream, each old enough that what was read of it is kept.
    settle();
    let first = &proposed.change_url;
    holds(
        &host,
        "filled",
        &[(
            first,
            repository,
            &proposed.branch,
            "closed-without-landing",
        )],
    );
    assert!(kept.is_file(), "the premise: the addresses are kept");

    // Another process, on streams already read and on one that was not there.
    let both = "work/both";
    let cut_from = &work[3].head;
    host.git(&host.checkout(repository), &["branch", both, cut_from]);
    let [second, third, fourth] =
        [&merged.branch, both, &replaced.branch].map(|branch| host.squashes(repository, branch));
    host.records(
        &proposed.session,
        repository,
        &[opened(9001, &proposed.branch)],
    );
    host.records(&merged.session, repository, &[landed(&second)]);
    host.records("s-both", repository, &[opened(9003, both), landed(&third)]);
    let (proposed_url, both_url) = (url(9001), url(9003));
    let recorded = [
        (
            proposed_url.as_str(),
            repository,
            proposed.branch.as_str(),
            "closed-without-landing",
        ),
        (
            merged.change_url.as_str(),
            repository,
            merged.branch.as_str(),
            "landed",
        ),
        (
            second.as_str(),
            repository,
            merged.branch.as_str(),
            "landed",
        ),
        (&second[..9], repository, merged.branch.as_str(), "landed"),
        (both_url.as_str(), repository, both, "landed"),
        (third.as_str(), repository, both, "landed"),
    ];
    holds(&host, "recorded by another process", &recorded);

    // A stream replaced by one that names another change request and another commit.
    let of_replaced = [
        (
            EventKind::Push,
            json!({"branch": replaced.branch, "remote": "origin"}),
        ),
        opened(9004, &replaced.branch),
        landed(&fourth),
    ];
    let text = host.same_size(&replaced.session, repository, &of_replaced);
    host.replaces(&replaced.session, &text);
    let replaced_url = url(9004);
    let now = [
        (
            replaced_url.as_str(),
            repository,
            replaced.branch.as_str(),
            "landed",
        ),
        (
            fourth.as_str(),
            repository,
            replaced.branch.as_str(),
            "landed",
        ),
    ];
    holds(&host, "replaced by one of its size and time", &now);
    let gone = host
        .onevcs(host.home(), &["status", &replaced.change_url])
        .output()
        .expect("onevcs runs");
    assert!(
        !gone.status.success(),
        "the address the stream no longer names"
    );

    // And with the file torn, and with no file.
    let whole = std::fs::read(&kept).expect("the addresses");
    std::fs::write(&kept, &whole[..whole.len() / 2]).expect("a torn file");
    holds(&host, "torn", &recorded);
    holds(&host, "torn, and replaced", &now);
    std::fs::remove_file(&kept).expect("no file");
    holds(&host, "missing", &recorded);
    holds(&host, "missing, and replaced", &now);
}
