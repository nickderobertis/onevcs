//! `onevcs host artifacts|commits|merged-change`, driven through the built binary and the
//! real `gh` against a GitHub stand-in on loopback.
//!
//! Unlike the replay beside it, nothing stands in for `gh` here: the binary runs the `gh`
//! on `PATH`, told `GH_HOST=github.localhost` — the one host `gh` addresses over plain
//! HTTP, at `http://api.github.localhost/` — and `HTTP_PROXY` naming this process's
//! listener, so every request `gh` sends arrives here with its headers, conditional ones
//! included. The stand-in pages every listing two to a page with GitHub's own `Link`
//! shape (`https://api.github.com/repositories/<id>/...`), sends an `ETag` with each page,
//! answers a matching `If-None-Match` with 304, and keeps two records: every request it
//! received, and the ones it charged, charging each as GitHub does — all but a 304.
//! Every journey holds an answer's `cost` and `charged` to those two records.
//!
//! Every object it serves is a real GitHub response with the journey's values written
//! over it: `tests/fixtures/host-queries/recordings/recorded-for-the-stand-in/` holds one
//! artifact, one commit and one pull request as GitHub listed them, and [`shaped`]
//! refuses to write a field the recording does not carry, so the stand-in cannot drift
//! from GitHub's shapes.

// llmlint: ignore-file[expensive_tests_stay_behind_their_own_edge] measured, not assumed:
// each journey here runs in 0.1–0.8s (the whole module in under a second on eight
// threads), against one loopback listener and the `gh` already on the host, and it sits
// in `onevcs-e2e` beside the replayed host-query journeys it extends. Its inputs are the
// crate it drives; a tier of its own would buy no measurable time.
// llmlint: ignore-file[e2e_not_mocked] GitHub is the boundary these queries exist to
// read, and an offline, credential-free gate cannot reach it. The real `gh` is run and
// only GitHub's end is stood in for, over HTTP, answering in GitHub's REST shapes.

use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use serde_json::{json, Value};
use sha2::Digest as _;

use crate::support::onevcs;

const REPO: &str = "budget-owner/budget-app";
const REPOSITORY_ID: u64 = 4242;
const FORK_ID: u64 = 9191;
const TOKEN: &str = "stand-in-token";
/// Every listing is served this many to a page, so each walk follows its `Link`s.
const PAGE: usize = 2;

/// What the stand-in holds, and what it has been asked.
#[derive(Default)]
struct World {
    /// Every artifact, newest first, as GitHub lists them.
    artifacts: Vec<Value>,
    /// Each branch's commits, newest first.
    commits: BTreeMap<String, Vec<Value>>,
    /// The pull requests GitHub associates with each commit.
    pulls: BTreeMap<String, Vec<Value>>,
    /// A request whose path and query starts with this is answered 500.
    failing: Option<String>,
    /// How each page names its `ETag`.
    etags: Etags,
    /// Whether the artifact listing ignores its `name` filter, as a host could.
    unfiltered: bool,
    /// Every request received, as its path and query.
    received: Vec<String>,
    /// The requests charged against the allowance.
    charged: Vec<String>,
}

/// How the stand-in's pages carry an `ETag`.
#[derive(Default, Clone, Copy, PartialEq, Eq)]
enum Etags {
    /// Each page's digest as a weak `ETag`, and on its 304 the strong spelling of the
    /// same one, as GitHub sends them.
    #[default]
    Digest,
    /// The digest on a page, and none on its 304.
    BareNotModified,
    /// None at all.
    Absent,
    /// One longer than any `ETag` this build sends back.
    Oversized,
}

struct StandIn {
    port: u16,
    world: Arc<Mutex<World>>,
    dir: tempfile::TempDir,
}

impl StandIn {
    fn start(world: World) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").expect("a loopback port");
        let port = listener.local_addr().expect("bound").port();
        let world = Arc::new(Mutex::new(world));
        let serving = Arc::clone(&world);
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                serve(stream, &serving);
            }
        });
        StandIn {
            port,
            world,
            dir: tempfile::tempdir().expect("a scratch directory"),
        }
    }

    fn world(&self) -> std::sync::MutexGuard<'_, World> {
        self.world.lock().expect("the world is not poisoned")
    }

    /// The built binary, running the real `gh`, which reaches only this stand-in.
    fn query(&self, args: &[&str]) -> std::process::Output {
        let mut command = onevcs();
        command
            .env_clear()
            .env("PATH", path_with_real_gh())
            .env("HOME", self.dir.path())
            .env("ONEVCS_HOME", self.dir.path().join("onevcs-home"))
            .env("GH_CONFIG_DIR", self.dir.path().join("gh-config"))
            .env("GH_HOST", "github.localhost")
            .env("HTTP_PROXY", format!("http://127.0.0.1:{}", self.port))
            .env("GH_NO_UPDATE_NOTIFIER", "1")
            // `gh` would otherwise ask a desktop keyring over D-Bus, which on a host with a
            // session bus starts a service of the test's.
            .env("DBUS_SESSION_BUS_ADDRESS", "disabled:")
            .env("GH_TOKEN", TOKEN)
            .current_dir(self.dir.path())
            .arg("host")
            .args(args);
        if let Some(profile) = std::env::var_os("LLVM_PROFILE_FILE") {
            command.env("LLVM_PROFILE_FILE", profile);
        }
        command.output().expect("the query ran")
    }

    /// A query that answers: its answer, held to what the stand-in received and charged
    /// while it ran.
    fn answer(&self, args: &[&str]) -> Value {
        let (received, charged) = self.counts();
        let output = self.query(args);
        assert!(
            output.status.success(),
            "onevcs host {args:?} failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(
            output.stderr.is_empty(),
            "an answer writes nothing on stderr"
        );
        let answer: Value = serde_json::from_slice(&output.stdout).expect("one JSON document");
        assert_eq!(answer["schema_version"], 1, "{answer}");
        assert_eq!(answer["repository"], REPO, "{answer}");
        self.held_to_the_record(&answer, received, charged);
        answer
    }

    /// A query that fails: exit 1, one line on stderr, and the failure object, held to
    /// what the stand-in received while it ran.
    fn refusal(&self, args: &[&str]) -> Value {
        let (received, charged) = self.counts();
        let output = self.query(args);
        assert_eq!(output.status.code(), Some(1), "{output:?}");
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert_eq!(stderr.trim_end().lines().count(), 1, "one line: {stderr:?}");
        let failure: Value = serde_json::from_slice(&output.stdout).expect("a failure object");
        assert_eq!(
            stderr,
            format!(
                "onevcs: {}\n",
                failure["reason"].as_str().expect("a reason")
            )
        );
        self.held_to_the_record(&failure, received, charged);
        failure
    }

    fn counts(&self) -> (usize, usize) {
        let world = self.world();
        (world.received.len(), world.charged.len())
    }

    /// Every request the stand-in received since `received` is in `cost.requests`, in
    /// order, and `cost.rest_requests` in number; the ones it charged since `charged`
    /// are `charged` in number, where the answer reports one.
    fn held_to_the_record(&self, answer: &Value, received: usize, charged: usize) {
        let world = self.world();
        let sent: Vec<String> = answer["cost"]["requests"]
            .as_array()
            .expect("cost.requests")
            .iter()
            .map(|r| r.as_str().expect("a request").to_owned())
            .collect();
        assert_eq!(
            sent,
            world.received[received..],
            "cost.requests is what arrived"
        );
        assert_eq!(answer["cost"]["rest_requests"], sent.len(), "{answer}");
        assert_eq!(answer["cost"]["graphql_points"], 0, "{answer}");
        if answer.get("charged").is_some() {
            assert_eq!(
                answer["charged"],
                world.charged.len() - charged,
                "charged is what the stand-in charged: {answer}"
            );
        }
    }
}

/// `PATH` as the test runs under it, which must hold the real `gh`: a journey that
/// passed without it would prove nothing about the requests `gh` sends.
fn path_with_real_gh() -> std::ffi::OsString {
    let path = std::env::var_os("PATH").unwrap_or_default();
    let found = std::env::split_paths(&path)
        .map(|dir| dir.join(format!("gh{}", std::env::consts::EXE_SUFFIX)))
        .any(|candidate: PathBuf| candidate.is_file());
    assert!(
        found,
        "these journeys run the real `gh`, and none is on PATH: install the GitHub CLI"
    );
    path
}

fn serve(stream: TcpStream, world: &Mutex<World>) {
    let mut reader = BufReader::new(stream.try_clone().expect("a stream clones"));
    let mut line = String::new();
    if reader.read_line(&mut line).unwrap_or(0) == 0 {
        return;
    }
    let target = line
        .split_whitespace()
        .nth(1)
        .unwrap_or_default()
        .to_owned();
    let mut headers = BTreeMap::new();
    loop {
        let mut header = String::new();
        if reader.read_line(&mut header).unwrap_or(0) == 0 || header == "\r\n" {
            break;
        }
        if let Some((name, value)) = header.split_once(':') {
            headers.insert(name.trim().to_ascii_lowercase(), value.trim().to_owned());
        }
    }
    if let Some(length) = headers.get("content-length").and_then(|v| v.parse().ok()) {
        let mut body = vec![0; length];
        let _ = reader.read_exact(&mut body);
    }
    let (status, extra, body) = respond(world, &target, &headers);
    let mut stream = stream;
    let _ = write!(
        stream,
        "HTTP/1.1 {status} {}\r\nContent-Type: application/json; charset=utf-8\r\n\
         Content-Length: {}\r\nConnection: close\r\n{extra}\r\n{body}",
        if status == 304 { "Not Modified" } else { "X" },
        body.len()
    );
}

/// Answer one request, recording it, and charging it unless it is answered 304.
fn respond(
    world: &Mutex<World>,
    target: &str,
    headers: &BTreeMap<String, String>,
) -> (u16, String, String) {
    let mut world = world.lock().expect("the world is not poisoned");
    let asked = target
        .strip_prefix("http://api.github.localhost/")
        .unwrap_or(target)
        .to_owned();
    world.received.push(asked.clone());
    let (status, extra, body) = answer(&world, &asked, headers);
    if status != 304 {
        world.charged.push(asked);
    }
    let used = world.charged.len();
    (
        status,
        format!("{extra}X-Ratelimit-Limit: 5000\r\nX-Ratelimit-Used: {used}\r\n"),
        body,
    )
}

fn answer(world: &World, asked: &str, headers: &BTreeMap<String, String>) -> (u16, String, String) {
    if headers.get("authorization").map(String::as_str) != Some(&format!("token {TOKEN}")) {
        return (
            401,
            String::new(),
            json!({"message": "Bad credentials"}).to_string(),
        );
    }
    if world
        .failing
        .as_deref()
        .is_some_and(|f| asked.starts_with(f))
    {
        return (
            500,
            String::new(),
            json!({"message": "Server Error"}).to_string(),
        );
    }
    let (path, query) = asked.split_once('?').unwrap_or((asked, ""));
    let query: BTreeMap<String, String> = query
        .split('&')
        .filter_map(|pair| pair.split_once('='))
        .map(|(k, v)| (k.to_owned(), decoded(v)))
        .collect();
    let own = format!("repositories/{REPOSITORY_ID}/");
    let path = path
        .strip_prefix(&own)
        .map_or_else(|| path.to_owned(), |rest| format!("repos/{REPO}/{rest}"));
    let Some(rest) = path.strip_prefix(&format!("repos/{REPO}/")) else {
        return not_found();
    };
    let page: usize = query.get("page").and_then(|p| p.parse().ok()).unwrap_or(1);
    let segments: Vec<&str> = rest.split('/').collect();
    match segments[..] {
        ["actions", "artifacts"] => {
            let name = query.get("name").cloned().unwrap_or_default();
            let all: Vec<Value> = world
                .artifacts
                .iter()
                .filter(|artifact| world.unfiltered || artifact["name"] == name.as_str())
                .cloned()
                .collect();
            let total = all.len();
            let (items, link) = paged(all, page, "actions/artifacts", &query);
            listing(
                json!({"total_count": total, "artifacts": items}),
                link,
                headers,
                world.etags,
            )
        }
        ["commits"] => {
            let branch = query.get("sha").cloned().unwrap_or_default();
            let Some(all) = world.commits.get(&branch) else {
                return not_found();
            };
            let since = query.get("since").cloned();
            let all: Vec<Value> = all
                .iter()
                .filter(|commit| {
                    since.as_deref().is_none_or(|since| {
                        commit["commit"]["committer"]["date"]
                            .as_str()
                            .expect("a date")
                            >= since
                    })
                })
                .cloned()
                .collect();
            let (items, link) = paged(all, page, "commits", &query);
            listing(Value::Array(items), link, headers, world.etags)
        }
        ["commits", sha, "pulls"] => {
            if !world.commits.values().flatten().any(|c| c["sha"] == sha) {
                return (
                    422,
                    String::new(),
                    json!({"message": format!("No commit found for SHA: {sha}")}).to_string(),
                );
            }
            let all = world.pulls.get(sha).cloned().unwrap_or_default();
            let (items, link) = paged(all, page, &format!("commits/{sha}/pulls"), &query);
            listing(Value::Array(items), link, headers, world.etags)
        }
        _ => not_found(),
    }
}

fn not_found() -> (u16, String, String) {
    (
        404,
        String::new(),
        json!({"message": "Not Found"}).to_string(),
    )
}

/// One page of `all`, and the `Link` header naming the next where there is one, in the
/// `repositories/<id>` spelling GitHub links with.
fn paged(
    all: Vec<Value>,
    page: usize,
    route: &str,
    query: &BTreeMap<String, String>,
) -> (Vec<Value>, String) {
    let start = (page - 1) * PAGE;
    let items: Vec<Value> = all.iter().skip(start).take(PAGE).cloned().collect();
    if start + PAGE >= all.len() {
        return (items, String::new());
    }
    let mut kept: Vec<String> = query
        .iter()
        .filter(|(k, _)| k.as_str() != "page")
        .map(|(k, v)| format!("{k}={}", encoded(v)))
        .collect();
    kept.push(format!("page={}", page + 1));
    let link = format!(
        "Link: <https://api.github.com/repositories/{REPOSITORY_ID}/{route}?{}>; rel=\"next\"\r\n",
        kept.join("&")
    );
    (items, link)
}

/// A page with its `ETag`, or 304 where the request names that `ETag`.
fn listing(
    body: Value,
    link: String,
    headers: &BTreeMap<String, String>,
    etags: Etags,
) -> (u16, String, String) {
    let text = body.to_string();
    let digest = sha2::Sha256::digest(text.as_bytes());
    let hex: String = digest.iter().map(|b| format!("{b:02x}")).collect();
    let etag = match etags {
        Etags::Oversized => format!("W/\"{}\"", hex.repeat(4)),
        _ => format!("W/\"{hex}\""),
    };
    let sent = |etag: &str| match etags {
        Etags::Absent => String::new(),
        _ => format!("Etag: {etag}\r\n"),
    };
    if headers.get("if-none-match") == Some(&etag) {
        let named = match etags {
            Etags::BareNotModified => String::new(),
            _ => sent(etag.trim_start_matches("W/")),
        };
        return (304, named, String::new());
    }
    (200, format!("{}{link}", sent(&etag)), text)
}

/// The first object of the body `recording` holds under `list` (the whole body where
/// `list` is empty): one real GitHub response's object, to write a journey's values over.
fn recorded(recording: &str, list: &str) -> Value {
    let path = super::fixtures()
        .join("recordings/recorded-for-the-stand-in")
        .join(format!("{recording}.json"));
    let text = std::fs::read_to_string(&path)
        .unwrap_or_else(|e| panic!("the recording {}: {e}", path.display()));
    let envelope: Value = serde_json::from_str(&text).expect("a recording is JSON");
    let body = &envelope["body"];
    let items = if list.is_empty() { body } else { &body[list] };
    items[0].clone()
}

/// `template` with `values` written over it, refusing any field `template` does not
/// carry: what the stand-in serves is GitHub's own shape.
fn shaped(mut template: Value, values: &Value) -> Value {
    fn over(at: &mut Value, values: &Value, path: &str) {
        for (key, value) in values.as_object().expect("values are an object") {
            let field = at
                .get_mut(key)
                .unwrap_or_else(|| panic!("GitHub's response carries no {path}{key}"));
            if value.is_object() && field.is_object() {
                over(field, value, &format!("{path}{key}."));
            } else {
                *field = value.clone();
            }
        }
    }
    over(&mut template, values, "");
    template
}

fn decoded(value: &str) -> String {
    let bytes = value.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let Ok(byte) = u8::from_str_radix(&value[i + 1..i + 3], 16) {
                out.push(byte);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8(out).expect("UTF-8")
}

fn encoded(value: &str) -> String {
    value
        .bytes()
        .map(|b| {
            if b.is_ascii_alphanumeric() || b"-_.~/".contains(&b) {
                char::from(b).to_string()
            } else {
                format!("%{b:02X}")
            }
        })
        .collect()
}

fn sha_of(n: u64) -> String {
    format!("{n:040x}")
}

/// An artifact as GitHub lists it, uploaded by run `run` at `head_sha` on `branch`.
fn artifact(id: u64, name: &str, run: u64, branch: &str, head: u64, head_repository: u64) -> Value {
    shaped(
        recorded("artifacts", "artifacts"),
        &json!({
            "id": id,
            "node_id": format!("MDg6QXJ0aWZhY3Qx{id}"),
            "name": name,
            "size_in_bytes": id * 10,
            "url": format!("https://api.github.com/repos/{REPO}/actions/artifacts/{id}"),
            "archive_download_url": format!("https://api.github.com/repos/{REPO}/actions/artifacts/{id}/zip"),
            "expired": false,
            "digest": "sha256:00",
            "created_at": format!("2026-12-{:02}T10:00:00Z", 1 + id % 28),
            "updated_at": format!("2026-12-{:02}T10:00:00Z", 1 + id % 28),
            "expires_at": format!("2027-03-{:02}T10:00:00Z", 1 + id % 28),
            "workflow_run": {
                "id": run,
                "repository_id": REPOSITORY_ID,
                "head_repository_id": head_repository,
                "head_branch": branch,
                "head_sha": sha_of(head),
            },
        }),
    )
}

/// Five `budget-results` artifacts, newest first, with one of another name among them:
/// the third is a fork's run on a branch it also calls `main`, and the fifth expired.
fn budget_world() -> World {
    let mut artifacts = vec![
        artifact(905, "budget-results", 55, "main", 5, REPOSITORY_ID),
        artifact(904, "budget-results", 54, "feature/x", 4, REPOSITORY_ID),
        artifact(903, "coverage", 54, "feature/x", 4, REPOSITORY_ID),
        artifact(902, "budget-results", 53, "main", 3, FORK_ID),
        artifact(901, "budget-results", 52, "main", 2, REPOSITORY_ID),
        artifact(900, "budget-results", 51, "main", 1, REPOSITORY_ID),
    ];
    // GitHub's listing names no attempt; one that did is passed through.
    artifacts[1]["workflow_run"]["run_attempt"] = json!(2);
    artifacts[5]["expired"] = json!(true);
    artifacts[5]["expires_at"] = Value::Null;
    World {
        artifacts,
        ..World::default()
    }
}

fn ids(answer: &Value) -> Vec<String> {
    answer["artifacts"]
        .as_array()
        .expect("artifacts")
        .iter()
        .map(|a| a["id"].as_str().expect("a string id").to_owned())
        .collect()
}

#[test]
fn every_artifact_of_a_name_is_listed_newest_first_across_pages_with_its_run() {
    let host = StandIn::start(budget_world());
    let answer = host.answer(&["artifacts", "--repo", REPO, "--name", "budget-results"]);
    assert_eq!(ids(&answer), ["905", "904", "902", "901", "900"]);
    assert_eq!(answer["name"], "budget-results");
    assert_eq!(answer["complete"], true);
    assert_eq!(answer["newest_page_unchanged"], false);
    assert!(
        answer["revision"]
            .as_str()
            .is_some_and(|r| r.starts_with("W/")),
        "{answer}"
    );
    // Five artifacts at two a page are three pages, each sent and each charged.
    assert_eq!(answer["charged"], 3);
    assert_eq!(
        answer["cost"]["requests"],
        json!([
            format!("repos/{REPO}/actions/artifacts?name=budget-results&per_page=100"),
            format!("repositories/{REPOSITORY_ID}/actions/artifacts?name=budget-results&per_page=100&page=2"),
            format!("repositories/{REPOSITORY_ID}/actions/artifacts?name=budget-results&per_page=100&page=3"),
        ])
    );
    assert_eq!(
        answer["artifacts"][0],
        json!({
            "id": "905",
            "size_bytes": 9050,
            "expired": false,
            "created_at": "2026-12-10T10:00:00Z",
            "expires_at": "2027-03-10T10:00:00Z",
            "run_id": "55",
            "run_attempt": null,
            "head_branch": "main",
            "head_sha": sha_of(5),
            "same_repository": true,
        }),
        "the documented artifact object"
    );
    assert_eq!(answer["artifacts"][1]["run_attempt"], 2);
    // A fork's run on a branch it calls `main` is told apart by its head repository.
    let fork = &answer["artifacts"][2];
    assert_eq!(
        (fork["id"].as_str(), fork["head_branch"].as_str()),
        (Some("902"), Some("main"))
    );
    assert_eq!(fork["same_repository"], false);
    // An expired artifact stays listed, and says so.
    let expired = &answer["artifacts"][4];
    assert_eq!(expired["expired"], true);
    assert_eq!(expired["expires_at"], Value::Null);
}

#[test]
fn after_a_known_artifact_one_request_answers_only_what_is_newer() {
    let host = StandIn::start(budget_world());
    let answer = host.answer(&[
        "artifacts",
        "--repo",
        REPO,
        "--name",
        "budget-results",
        "--after",
        "904",
    ]);
    assert_eq!(ids(&answer), ["905"]);
    assert_eq!(answer["cost"]["rest_requests"], 1);
    assert_eq!(answer["charged"], 1);
    assert_eq!(answer["complete"], true);
    // An id on a later page stops the walk at the page holding it.
    let answer = host.answer(&[
        "artifacts",
        "--repo",
        REPO,
        "--name",
        "budget-results",
        "--after",
        "901",
    ]);
    assert_eq!(ids(&answer), ["905", "904", "902"]);
    assert_eq!(answer["cost"]["rest_requests"], 2);
}

#[test]
fn a_listing_asked_again_with_its_revision_is_uncharged_until_its_newest_page_changes() {
    let host = StandIn::start(budget_world());
    let first = host.answer(&[
        "artifacts",
        "--repo",
        REPO,
        "--name",
        "budget-results",
        "--after",
        "904",
    ]);
    let revision = first["revision"].as_str().expect("a revision").to_owned();

    let again = host.answer(&[
        "artifacts",
        "--repo",
        REPO,
        "--name",
        "budget-results",
        "--after",
        "904",
        "--if-changed-from",
        &revision,
    ]);
    assert_eq!(again["newest_page_unchanged"], true, "{again}");
    assert_eq!(again["artifacts"], json!([]));
    assert_eq!(again["charged"], 0);
    // The conditional request is still a request sent.
    assert_eq!(again["cost"]["rest_requests"], 1);
    assert_eq!(again["revision"], revision.as_str());
    assert_eq!(again["complete"], true);

    // A run uploads another: the same question now answers it, under a new revision,
    // and is charged.
    host.world().artifacts.insert(
        0,
        artifact(906, "budget-results", 56, "main", 6, REPOSITORY_ID),
    );
    let changed = host.answer(&[
        "artifacts",
        "--repo",
        REPO,
        "--name",
        "budget-results",
        "--after",
        "905",
        "--if-changed-from",
        &revision,
    ]);
    assert_eq!(changed["newest_page_unchanged"], false, "{changed}");
    assert_eq!(ids(&changed), ["906"]);
    assert_eq!(changed["charged"], 1);
    assert_eq!(changed["cost"]["rest_requests"], 1);
    assert_ne!(changed["revision"], revision.as_str());
}

/// The documented limit of a revision: only the newest page is asked again, so a change
/// on an older page alone goes unseen until the caller lists without the revision.
#[test]
fn a_revision_vouches_for_the_newest_page_only_and_a_change_on_an_older_one_goes_unseen() {
    let host = StandIn::start(budget_world());
    let first = host.answer(&["artifacts", "--repo", REPO, "--name", "budget-results"]);
    assert_eq!(first["artifacts"][3]["expired"], false, "{first}");
    let revision = first["revision"].as_str().expect("a revision").to_owned();

    // Artifact 901 expires; it sits on the third page, past the newest.
    let older = host
        .world()
        .artifacts
        .iter()
        .position(|a| a["id"] == 901)
        .expect("artifact 901");
    host.world().artifacts[older]["expired"] = json!(true);

    let again = host.answer(&[
        "artifacts",
        "--repo",
        REPO,
        "--name",
        "budget-results",
        "--if-changed-from",
        &revision,
    ]);
    assert_eq!(again["newest_page_unchanged"], true, "{again}");
    assert_eq!(again["artifacts"], json!([]));
    assert_eq!(again["charged"], 0);
    assert_eq!(again["cost"]["rest_requests"], 1);

    let relisted = host.answer(&["artifacts", "--repo", REPO, "--name", "budget-results"]);
    assert_eq!(relisted["newest_page_unchanged"], false);
    assert_eq!(relisted["artifacts"][3]["id"], "901");
    assert_eq!(relisted["artifacts"][3]["expired"], true, "{relisted}");
}

#[test]
fn a_page_bound_reached_first_answers_incomplete_and_a_failed_page_is_an_error_with_its_cost() {
    let host = StandIn::start(budget_world());
    let bounded = host.answer(&[
        "artifacts",
        "--repo",
        REPO,
        "--name",
        "budget-results",
        "--max-pages",
        "2",
    ]);
    assert_eq!(ids(&bounded), ["905", "904", "902", "901"]);
    assert_eq!(bounded["complete"], false);
    assert_eq!(bounded["cost"]["rest_requests"], 2);

    host.world().failing = Some(format!("repositories/{REPOSITORY_ID}/actions/artifacts"));
    let failure = host.refusal(&["artifacts", "--repo", REPO, "--name", "budget-results"]);
    assert_eq!(failure["cost"]["rest_requests"], 2, "{failure}");
    assert!(
        failure["reason"]
            .as_str()
            .is_some_and(|r| r.contains("500")),
        "{failure}"
    );

    // Refused before any request: nothing reaches the stand-in.
    for args in [
        [
            "artifacts",
            "--repo",
            REPO,
            "--name",
            "budget-results",
            "--max-pages",
            "0",
        ],
        [
            "artifacts",
            "--repo",
            REPO,
            "--name",
            " ",
            "--max-pages",
            "1",
        ],
        [
            "artifacts",
            "--repo",
            REPO,
            "--name",
            "x",
            "--if-changed-from",
            "\u{7}",
        ],
    ] {
        let failure = host.refusal(&args);
        assert_eq!(failure["cost"]["rest_requests"], 0, "{failure}");
    }

    // A revision is at most 200 bytes: one longer is refused before any request, and
    // one of exactly 200 is asked with, and answers the listing it does not match.
    host.world().failing = None;
    let longest = "r".repeat(200);
    let past = "r".repeat(201);
    let refused = host.refusal(&[
        "artifacts",
        "--repo",
        REPO,
        "--name",
        "budget-results",
        "--if-changed-from",
        &past,
    ]);
    assert_eq!(refused["cost"]["rest_requests"], 0, "{refused}");
    let asked = host.answer(&[
        "artifacts",
        "--repo",
        REPO,
        "--name",
        "budget-results",
        "--if-changed-from",
        &longest,
        "--max-pages",
        "1",
    ]);
    assert_eq!(asked["newest_page_unchanged"], false, "{asked}");
    assert_eq!(asked["cost"]["rest_requests"], 1, "{asked}");
}

/// A commit as GitHub's listing carries it, by a named author with an address.
fn commit(n: u64, parents: &[u64], message: &str, date: &str) -> Value {
    shaped(
        recorded("commits", ""),
        &json!({
            "sha": sha_of(n),
            "commit": {
                "author": {"name": format!("Author {n}"), "email": format!("author{n}@example.invalid"), "date": date},
                "committer": {"date": date},
                "message": message,
            },
            "url": format!("https://api.github.com/repos/{REPO}/commits/{}", sha_of(n)),
            "html_url": format!("https://github.com/{REPO}/commit/{}", sha_of(n)),
            "author": {"login": format!("login{n}")},
            "parents": parents
                .iter()
                .map(|p| json!({"sha": sha_of(*p), "url": "", "html_url": ""}))
                .collect::<Vec<_>>(),
        }),
    )
}

fn commit_world() -> World {
    let main = vec![
        commit(
            5,
            &[4, 14],
            "Merge pull request #7\n\nfrom feature",
            "2026-12-05T10:00:00Z",
        ),
        commit(4, &[3], "feat: four\n\nbody text", "2026-12-04T10:00:00Z"),
        commit(14, &[3], "work on the branch", "2026-12-03T12:00:00Z"),
        commit(3, &[2], "fix: three", "2026-12-03T10:00:00Z"),
        commit(2, &[1], "two", "2026-12-02T10:00:00Z"),
        commit(1, &[], "root", "2026-12-01T10:00:00Z"),
    ];
    let pull = |number: u64, merged: bool, head: u64, merge: Option<u64>| {
        shaped(
            recorded("pulls", ""),
            &json!({
                "number": number,
                "title": format!("change {number}"),
                "state": if merged { "closed" } else { "open" },
                "base": {"ref": "main"},
                "head": {"sha": sha_of(head), "ref": "feature"},
                "created_at": "2026-12-03T09:00:00Z",
                "merged_at": if merged { json!("2026-12-05T10:00:00Z") } else { Value::Null },
                "merge_commit_sha": merge.map(sha_of),
            }),
        )
    };
    let mut pulls = BTreeMap::new();
    // #7 merged by commit 5, and contains commit 14, its head.
    pulls.insert(sha_of(5), vec![pull(7, true, 14, Some(5))]);
    pulls.insert(sha_of(14), vec![pull(7, true, 14, Some(5))]);
    // Commit 4 is contained by an open change request whose test merge is not it, and by
    // a merged one that squashed it into another commit.
    pulls.insert(
        sha_of(4),
        vec![pull(8, false, 4, Some(40)), pull(9, true, 4, Some(41))],
    );
    // Commit 2 is touched by three change requests, the last of them the one whose merge
    // made it, and commit 1 by three that none of: each listing runs over two pages.
    let unrelated = |number| pull(number, true, 30 + number, Some(60 + number));
    pulls.insert(
        sha_of(2),
        vec![unrelated(11), unrelated(12), pull(13, true, 2, Some(2))],
    );
    pulls.insert(sha_of(1), vec![unrelated(14), unrelated(15), unrelated(16)]);
    // Commit 21 is the very commit an open change request names as its test merge.
    pulls.insert(sha_of(21), vec![pull(10, false, 21, Some(21))]);
    let mut commits = BTreeMap::new();
    commits.insert("main".to_owned(), main);
    // A branch whose name must be percent-encoded into the query.
    commits.insert(
        "feature/a+b".to_owned(),
        vec![commit(21, &[3], "on a feature", "2026-12-06T10:00:00Z")],
    );
    World {
        commits,
        pulls,
        ..World::default()
    }
}

fn shas(answer: &Value) -> Vec<String> {
    answer["commits"]
        .as_array()
        .expect("commits")
        .iter()
        .map(|c| c["sha"].as_str().expect("a sha").to_owned())
        .collect()
}

#[test]
fn a_branch_commits_are_listed_newest_first_across_pages_and_after_a_known_one() {
    let host = StandIn::start(commit_world());
    let answer = host.answer(&["commits", "--repo", REPO, "--branch", "main"]);
    assert_eq!(
        shas(&answer),
        [5, 4, 14, 3, 2, 1].map(sha_of),
        "every commit, newest first"
    );
    assert_eq!(answer["branch"], "main");
    assert_eq!(answer["complete"], true);
    assert_eq!(answer["cost"]["rest_requests"], 3);
    assert_eq!(
        answer["commits"][0],
        json!({
            "sha": sha_of(5),
            "parents": [sha_of(4), sha_of(14)],
            "summary": "Merge pull request #7",
            "author": "Author 5",
            "committed_at": "2026-12-05T10:00:00Z",
            "url": format!("https://github.com/{REPO}/commit/{}", sha_of(5)),
        }),
        "the documented commit object"
    );
    assert!(
        !answer.to_string().contains("example.invalid"),
        "no author address reaches the answer: {answer}"
    );

    let newer = host.answer(&[
        "commits",
        "--repo",
        REPO,
        "--branch",
        "main",
        "--after",
        &sha_of(4),
    ]);
    assert_eq!(shas(&newer), [sha_of(5)]);
    assert_eq!(newer["cost"]["rest_requests"], 1);

    let since = host.answer(&[
        "commits",
        "--repo",
        REPO,
        "--branch",
        "main",
        "--since",
        "2026-12-04T00:00:00+00:00",
    ]);
    assert_eq!(shas(&since), [sha_of(5), sha_of(4)]);
    assert_eq!(
        since["cost"]["requests"][0],
        format!(
            "repos/{REPO}/commits?sha=main&per_page=100&since=2026-12-04T00%3A00%3A00%2B00%3A00"
        )
    );

    let bounded = host.answer(&[
        "commits",
        "--repo",
        REPO,
        "--branch",
        "main",
        "--max-pages",
        "1",
    ]);
    assert_eq!(shas(&bounded), [sha_of(5), sha_of(4)]);
    assert_eq!(bounded["complete"], false);

    let failure = host.refusal(&["commits", "--repo", REPO, "--branch", "gone"]);
    assert_eq!(failure["cost"]["rest_requests"], 1, "{failure}");
}

#[test]
fn a_merged_change_is_the_one_whose_merge_made_the_commit_and_never_one_that_contains_it() {
    let host = StandIn::start(commit_world());
    let merged = host.answer(&["merged-change", "--repo", REPO, "--commit", &sha_of(5)]);
    assert_eq!(merged["commit"], sha_of(5));
    assert_eq!(
        merged["change"],
        json!({
            "number": 7,
            "title": "change 7",
            "state": "closed",
            "base_ref": "main",
            "head_sha": sha_of(14),
            "created_at": "2026-12-03T09:00:00Z",
            "merged_at": "2026-12-05T10:00:00Z",
            "merge_commit_sha": sha_of(5),
        })
    );
    assert_eq!(merged["cost"]["rest_requests"], 1);
    // The head of #7 is contained by it, not made by its merge.
    let contained = host.answer(&["merged-change", "--repo", REPO, "--commit", &sha_of(14)]);
    assert_eq!(contained["change"], Value::Null, "{contained}");
    // An open change request's test merge, and a merge that made another commit, are
    // not this commit's merge either.
    let neither = host.answer(&["merged-change", "--repo", REPO, "--commit", &sha_of(4)]);
    assert_eq!(neither["change"], Value::Null, "{neither}");
    // Unmerged, a change request whose merge commit is this one did not make it.
    let unmerged = host.answer(&["merged-change", "--repo", REPO, "--commit", &sha_of(21)]);
    assert_eq!(unmerged["change"], Value::Null, "{unmerged}");
    assert_eq!(unmerged["cost"]["rest_requests"], 1);
    // Found on a later page, the walk ends there.
    let later = host.answer(&["merged-change", "--repo", REPO, "--commit", &sha_of(2)]);
    assert_eq!(later["change"]["number"], 13, "{later}");
    assert_eq!(later["cost"]["rest_requests"], 2);
    // Touched by none whose merge made it, every page is read and none answers.
    let none = host.answer(&["merged-change", "--repo", REPO, "--commit", &sha_of(1)]);
    assert_eq!(none["change"], Value::Null);
    assert_eq!(none["cost"]["rest_requests"], 2);
    // A commit no change request touches at all.
    let untouched = host.answer(&["merged-change", "--repo", REPO, "--commit", &sha_of(3)]);
    assert_eq!(untouched["change"], Value::Null);
    assert_eq!(untouched["cost"]["rest_requests"], 1);
    // One the host does not hold is its refusal, with its cost.
    let failure = host.refusal(&["merged-change", "--repo", REPO, "--commit", &sha_of(77)]);
    assert_eq!(failure["cost"]["rest_requests"], 1, "{failure}");
}

#[test]
fn a_listing_reads_ten_pages_where_no_bound_is_named() {
    let artifacts = (0..23)
        .rev()
        .map(|n| {
            artifact(
                1000 + n,
                "budget-results",
                70 + n,
                "main",
                n + 1,
                REPOSITORY_ID,
            )
        })
        .collect();
    let host = StandIn::start(World {
        artifacts,
        ..World::default()
    });
    let answer = host.answer(&["artifacts", "--repo", REPO, "--name", "budget-results"]);
    assert_eq!(answer["cost"]["rest_requests"], 10, "{answer}");
    assert_eq!(answer["artifacts"].as_array().map(Vec::len), Some(20));
    assert_eq!(answer["complete"], false);
}

#[test]
fn a_name_is_encoded_into_the_query_and_the_hosts_filter_is_checked_again() {
    let mut world = budget_world();
    world.artifacts.insert(
        0,
        artifact(910, "budget results+1", 60, "main", 9, REPOSITORY_ID),
    );
    let host = StandIn::start(world);
    let encoded = host.answer(&["artifacts", "--repo", REPO, "--name", "budget results+1"]);
    assert_eq!(ids(&encoded), ["910"]);
    assert_eq!(
        encoded["cost"]["requests"][0],
        format!("repos/{REPO}/actions/artifacts?name=budget%20results%2B1&per_page=100")
    );
    // A host that ignored the name: only artifacts of exactly that name are answered.
    host.world().unfiltered = true;
    let checked = host.answer(&["artifacts", "--repo", REPO, "--name", "budget-results"]);
    assert_eq!(ids(&checked), ["905", "904", "902", "901", "900"]);
}

#[test]
fn a_revision_is_null_where_the_host_sends_none_it_can_send_back_and_kept_on_a_bare_304() {
    for etags in [Etags::Absent, Etags::Oversized] {
        let host = StandIn::start(World {
            etags,
            ..budget_world()
        });
        let answer = host.answer(&["artifacts", "--repo", REPO, "--name", "budget-results"]);
        assert_eq!(answer["revision"], Value::Null, "{answer}");
    }
    let host = StandIn::start(World {
        etags: Etags::BareNotModified,
        ..budget_world()
    });
    let first = host.answer(&["artifacts", "--repo", REPO, "--name", "budget-results"]);
    let revision = first["revision"].as_str().expect("a revision").to_owned();
    let again = host.answer(&[
        "artifacts",
        "--repo",
        REPO,
        "--name",
        "budget-results",
        "--if-changed-from",
        &revision,
    ]);
    assert_eq!(again["newest_page_unchanged"], true, "{again}");
    assert_eq!(
        again["revision"],
        revision.as_str(),
        "the revision asked with"
    );
    assert_eq!(again["charged"], 0);
}

#[test]
fn a_ref_is_encoded_into_the_query_and_an_unusable_commits_request_sends_nothing() {
    let host = StandIn::start(commit_world());
    let answer = host.answer(&["commits", "--repo", REPO, "--branch", "feature/a+b"]);
    assert_eq!(shas(&answer), [sha_of(21)]);
    assert_eq!(
        answer["cost"]["requests"][0],
        format!("repos/{REPO}/commits?sha=feature/a%2Bb&per_page=100")
    );
    for args in [
        [
            "commits",
            "--repo",
            REPO,
            "--branch",
            " ",
            "--max-pages",
            "1",
        ],
        [
            "commits",
            "--repo",
            REPO,
            "--branch",
            "main",
            "--max-pages",
            "0",
        ],
    ] {
        let failure = host.refusal(&args);
        assert_eq!(failure["cost"]["rest_requests"], 0, "{failure}");
    }
}

#[test]
fn an_empty_listing_is_a_complete_answer_and_an_after_never_reached_reads_on() {
    let host = StandIn::start(budget_world());
    let empty = host.answer(&[
        "artifacts",
        "--repo",
        REPO,
        "--name",
        "nothing-by-this-name",
    ]);
    assert_eq!(empty["artifacts"], json!([]));
    assert_eq!(empty["complete"], true);
    assert_eq!(empty["cost"]["rest_requests"], 1);
    // An id the listing never holds — an artifact since deleted — reads to the end, or
    // to the bound.
    let whole = host.answer(&[
        "artifacts",
        "--repo",
        REPO,
        "--name",
        "budget-results",
        "--after",
        "777",
    ]);
    assert_eq!(ids(&whole), ["905", "904", "902", "901", "900"]);
    assert_eq!(whole["complete"], true);
    let bounded = host.answer(&[
        "artifacts",
        "--repo",
        REPO,
        "--name",
        "budget-results",
        "--after",
        "777",
        "--max-pages",
        "1",
    ]);
    assert_eq!(ids(&bounded), ["905", "904"]);
    assert_eq!(bounded["complete"], false);

    let host = StandIn::start(commit_world());
    let none = host.answer(&[
        "commits",
        "--repo",
        REPO,
        "--branch",
        "main",
        "--since",
        "2027-01-01T00:00:00Z",
    ]);
    assert_eq!(none["commits"], json!([]));
    assert_eq!(none["complete"], true);
    let whole = host.answer(&[
        "commits",
        "--repo",
        REPO,
        "--branch",
        "main",
        "--after",
        &sha_of(77),
    ]);
    assert_eq!(shas(&whole), [5, 4, 14, 3, 2, 1].map(sha_of));
    assert_eq!(whole["complete"], true);
}
