//! Prototype of `onevcs_testing::history`: an `ONEVCS_HOME` holding a stated amount of
//! history, its records written through onevcs's own types and emitter
//! (`onevcs::testing`), as `onevcs_testing::recovery` writes its own.
//!
//! Every fact is synthesized from the seed. The spread of one session's size is an
//! aggregate of a host's 5,856 streams: 883 bytes at the tenth percentile, 4.3 KB at the
//! median, 30 KB at the ninetieth and 204 KB at the ninety-ninth.

use std::collections::BTreeMap;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};

use onevcs::registry::{Checkout, Identity, Registry};
use onevcs::testing::{self, Ref, SessionSeed, Token};
use onevcs::{Error, EventKind, Result};
use serde_json::{json, Map, Value};

use crate::generate::Rng;

/// How much history to write.
#[derive(Debug, Clone)]
pub struct HistoryShape {
    /// Registered identities, each a real local git repository.
    pub repositories: usize,
    /// Closed sessions with a recorded event stream, over those repositories.
    pub sessions: usize,
    /// Mean recorded bytes of one session.
    pub bytes_per_session: usize,
    /// Recorded branches whose landing no record settles.
    pub undecided_branches: usize,
    /// The same shape and seed record the same facts.
    pub seed: u64,
}

/// One undecided branch, by the identity it belongs to.
#[derive(Debug, Clone)]
pub struct HistoryBranch {
    pub repository: String,
    pub branch: String,
    /// Beside the contract: the change request's place in the history, and the branch's commit.
    pub index: usize,
    pub head: String,
    /// And the session that opened it.
    pub session: String,
}

pub struct History {
    /// A complete `ONEVCS_HOME`.
    pub home: PathBuf,
    pub undecided: Vec<HistoryBranch>,
}

/// One session in this many still has its record; the rest left only their stream, as a
/// swept session does. A host's 5,856 streams stood beside 488 records.
const RECORDED: usize = 12;

/// Changed from onepipeline's copy: how far behind `main` an undecided branch forks, at
/// most. Half of the history made a branch's own cost grow with unrelated sessions.
const BEHIND: usize = 330;

struct Repository {
    key: String,
    alias: String,
    checkout: PathBuf,
    /// `main`'s commits, one per landed session of this repository.
    landed: Vec<String>,
    /// The undecided branches' commits, in order.
    undecided: Vec<String>,
}

pub fn write(root: &Path, shape: &HistoryShape) -> Result<History> {
    if shape.repositories == 0 || shape.undecided_branches > shape.sessions {
        return Err(invalid("a history needs a repository, and a session for each undecided branch"));
    }
    if root.exists() && std::fs::read_dir(root).map_err(io)?.next().is_some() {
        return Err(invalid(format!("history root {} must be empty", root.display())));
    }
    std::fs::create_dir_all(root).map_err(io)?;
    let root = std::fs::canonicalize(root).map_err(io)?;
    let home = root.join("home");
    std::fs::create_dir_all(&home).map_err(io)?;
    let rules = home.join("rules.yml");
    std::fs::write(&rules, "version: 1\nrules: []\ndefault: {publication: local-direct, approvals: none}\n").map_err(io)?;

    let repositories = side_by_side(shape.repositories, |index| repository(&root, shape, index))?;
    let mut registry = Registry {
        version: testing::registry_version(),
        identities: BTreeMap::new(),
        checkouts: BTreeMap::new(),
        rules: Some(rules),
    };
    for repository in &repositories {
        registry.identities.insert(repository.key.clone(), Identity::new(repository.key.clone(), "true"));
        registry.checkouts.insert(repository.alias.clone(), Checkout { path: repository.checkout.clone(), identity: repository.key.clone() });
    }
    testing::write_registry(&home, &registry)?;

    let mut rng = Rng::new(shape.seed);
    let mut sizes: Vec<f64> = (0..shape.sessions).map(|at| spread((at as f64 + 0.5) / shape.sessions as f64)).collect();
    for at in (1..sizes.len()).rev() {
        sizes.swap(at, rng.below(at as u64 + 1) as usize);
    }
    let scale = shape.bytes_per_session as f64 * shape.sessions as f64 / sizes.iter().sum::<f64>();
    let seeds: Vec<u64> = sizes.iter().map(|_| rng.below(u64::MAX - 1)).collect();
    side_by_side(shape.sessions, |index| {
        session(&root, &home, shape, &repositories, index, (sizes[index] * scale) as usize, seeds[index])
    })?;
    let undecided = (0..shape.undecided_branches)
        .map(|index| HistoryBranch {
            repository: repositories[index % shape.repositories].key.clone(),
            branch: undecided(index),
            index,
            session: token_of(index),
            head: repositories[index % shape.repositories].undecided[index / shape.repositories].clone(),
        })
        .collect();
    Ok(History { home, undecided })
}

/// The owner every synthetic identity has. No request reaches it: `gh` is the loopback's.
const HOSTED: &str = "github.com/synthetic";

pub fn change_url(repository: &str, index: usize) -> String {
    format!("https://{repository}/pull/{}", index + 1)
}

fn token_of(index: usize) -> String {
    format!("s-{:012x}", (index as u64 + 1).wrapping_mul(0x9E37_79B9_7F4A) & 0xFFFF_FFFF_FFFF)
}

fn undecided(index: usize) -> String {
    format!("work/undecided-{index:05}")
}

/// A session's bytes at quantile `u`, before the shape's mean is applied.
fn spread(u: f64) -> f64 {
    const AT: [(f64, f64); 7] = [(0.0, 700.0), (0.1, 883.0), (0.5, 4_344.0), (0.9, 29_937.0), (0.99, 203_509.0), (0.9995, 1_500_000.0), (1.0, 5_885_056.0)];
    let next = AT.iter().position(|(q, _)| u <= *q).unwrap_or(AT.len() - 1).max(1);
    let ((q0, a), (q1, b)) = (AT[next - 1], AT[next]);
    (a.ln() + (b.ln() - a.ln()) * (u - q0) / (q1 - q0)).exp()
}

/// One checkout and its bare origin: `main` with a commit per landed session, and each
/// undecided branch one commit off it, never merged.
fn repository(root: &Path, shape: &HistoryShape, index: usize) -> Result<Repository> {
    let alias = format!("r{index}");
    let checkout = root.join("checkouts").join(&alias);
    let origin = root.join("origins").join(format!("{alias}.git"));
    std::fs::create_dir_all(&checkout).map_err(io)?;
    std::fs::create_dir_all(origin.parent().expect("a parent")).map_err(io)?;
    git(&checkout, &["init", "-q", "-b", "main"], b"")?;
    git(&checkout, &["init", "-q", "--bare", "-b", "main", &origin.to_string_lossy()], b"")?;
    // A hosted identity whose origin git rewrites to the bare repository beside it, so every
    // read that asks which repository this is gets the answer a host's checkout gives.
    git(&checkout, &["remote", "add", "origin", &format!("https://{HOSTED}/{alias}.git")], b"")?;
    git(&checkout, &["config", &format!("url.{}/.insteadOf", root.join("origins").display()), &format!("https://{HOSTED}/")], b"")?;
    let mine = |at: &usize| at % shape.repositories == index;
    let landings = (shape.undecided_branches..shape.sessions).filter(mine).count();
    let mut import = Vec::new();
    let mut commit = |name: &str, mark: usize, from: Option<usize>, file: &str| {
        let body = format!("{file}\n").repeat(8);
        let subject = format!("feat: {file}");
        write!(import, "commit refs/heads/{name}\nmark :{mark}\ncommitter Fixture <fixture@example.invalid> {} +0000\ndata {}\n{subject}\n", 1_700_000_000 + mark, subject.len()).expect("memory");
        if let Some(from) = from {
            writeln!(import, "from :{from}").expect("memory");
        }
        write!(import, "M 100644 inline src/{file}.txt\ndata {}\n{body}\n", body.len()).expect("memory");
    };
    commit("main", 1, None, "seed");
    for at in 0..landings {
        commit("main", at + 2, Some(at + 1), &format!("landed-{at}"));
    }
    for (nth, at) in (0..shape.undecided_branches).filter(mine).enumerate() {
        commit(&undecided(at), landings + 2 + nth, Some(landings - (landings / 2).min(BEHIND) + 1), &format!("undecided-{at}"));
    }
    let marks = root.join(format!("marks-{index}"));
    git(&checkout, &["fast-import", "--quiet", &format!("--export-marks={}", marks.display())], &import)?;
    let mut by_mark: BTreeMap<usize, String> = BTreeMap::new();
    for line in std::fs::read_to_string(&marks).map_err(io)?.lines() {
        let (mark, sha) = line.trim_start_matches(':').split_once(' ').ok_or_else(|| invalid("a malformed export mark"))?;
        by_mark.insert(mark.parse().map_err(|_| invalid("a malformed export mark"))?, sha.to_owned());
    }
    std::fs::remove_file(&marks).map_err(io)?;
    git(&checkout, &["push", "-q", "origin", "--all"], b"")?;
    git(&checkout, &["symbolic-ref", "refs/remotes/origin/HEAD", "refs/remotes/origin/main"], b"")?;
    git(&checkout, &["reset", "-q", "--hard", "main"], b"")?;
    Ok(Repository {
        key: format!("{HOSTED}/{alias}"),
        alias,
        checkout,
        landed: (0..landings).map(|at| by_mark[&(at + 2)].clone()).collect(),
        undecided: (0..(0..shape.undecided_branches).filter(mine).count()).map(|nth| by_mark[&(landings + 2 + nth)].clone()).collect(),
    })
}

/// One session's stream at about `bytes`, and its record where it kept one.
fn session(root: &Path, home: &Path, shape: &HistoryShape, repositories: &[Repository], index: usize, bytes: usize, seed: u64) -> Result<()> {
    let mut rng = Rng::new(seed);
    let repository = &repositories[index % shape.repositories];
    let token = token_of(index);
    let open = index < shape.undecided_branches;
    let branch = if open { undecided(index) } else { format!("work/landed-{index:05}") };
    let run = root.join("sessions").join(&token);
    let url = change_url(&repository.key, index);
    let mut events: Vec<(EventKind, Map<String, Value>)> = vec![
        (EventKind::Fetch, object(json!({"remote": "origin", "checkout": repository.checkout}))),
        (EventKind::SessionOpened, object(json!({
            "token": token, "identity": repository.key, "branch": branch, "base": "main",
            "worktree": run.join("worktree"), "clone": run.join("clone"),
            "execution_checkout": repository.checkout, "publication_checkout": repository.checkout,
            "placement": {"kind": "run-root"}, "continued": false,
            "base_merge": {"decision": "skipped", "because": "the branch is new"}}))),
    ];
    let mut closing: Vec<(EventKind, Map<String, Value>)> = Vec::new();
    if bytes > 2_500 || open {
        events.push((EventKind::Push, object(json!({"branch": branch, "remote": "origin", "accepted": true, "output": "", "truncated": false}))));
        events.push((EventKind::ChangeOpened, object(json!({"url": url, "host": "github", "id": (index + 1).to_string(), "base": "main", "author": "fixture"}))));
    }
    if !open {
        let sha = &repository.landed[(index - shape.undecided_branches) / shape.repositories % repository.landed.len()];
        closing.push((EventKind::MergeCompleted, object(json!({"identity": repository.key, "branch": branch, "sha": sha}))));
    }
    closing.push((EventKind::SessionClosed, object(json!({"token": token, "branch": branch}))));
    // Envelope, labels and payload of each: what one record of a host's streams weighs.
    let envelope = 300 + repository.key.len();
    let weigh = |events: &[(EventKind, Map<String, Value>)]| events.iter().map(|(_, p)| envelope + serde_json::to_string(p).map_or(0, |t| t.len())).sum::<usize>();
    let mut weight = weigh(&events) + weigh(&closing);
    while weight + envelope < bytes {
        // The mix of a host's streams: checks 37%, release probes 16%, review reads 13%.
        let next = match rng.below(66) {
            0..=36 => (EventKind::ChangeCheck, object(json!({"name": format!("check-{}", rng.below(12)), "required": true, "status": "completed", "from_status": "in_progress", "conclusion": "success", "state": "success", "started_at": "2026-10-01T00:00:00Z", "completed_at": "2026-10-01T00:04:00Z", "url": url}))),
            37..=52 => (EventKind::ReleaseProbed, object(json!({"identity": repository.key, "target": "crate", "form": "script", "outcome": "released", "elapsed_ms": rng.below(900), "version": format!("0.{}.0", rng.below(90))}))),
            _ => (EventKind::ReviewCommentsRead, object(json!({"change_url": url, "count": rng.below(4), "unchanged": true, "marker_digest": format!("{:064x}", rng.below(u64::MAX - 1)), "cost": {"graphql_points": 1, "rest_requests": 0}}))),
        };
        weight += weigh(std::slice::from_ref(&next));
        events.push(next);
    }
    events.extend(closing);
    testing::write_events(home, &token, &repository.key, &events)?;
    if open || index % RECORDED == 0 {
        testing::write_session(home, &SessionSeed {
            token: Token::try_from(token).map_err(invalid)?,
            identity: repository.key.clone(),
            alias: repository.alias.clone(),
            branch: Ref::try_from(branch).map_err(invalid)?,
            checkout: repository.checkout.clone(),
            clone: run.join("clone"),
            worktree: run.join("worktree"),
            state: onevcs::Lifecycle::Closed,
            labels: BTreeMap::from([("launcher".into(), "synthetic".into())]),
        })?;
    }
    Ok(())
}

/// `work` for each of `0..count` over a few threads, in order.
pub fn side_by_side<T: Send, E: Send + From<Error>>(count: usize, work: impl Fn(usize) -> std::result::Result<T, E> + Sync) -> std::result::Result<Vec<T>, E> {
    let next = AtomicUsize::new(0);
    let mut done: Vec<(usize, T)> = std::thread::scope(|scope| {
        let threads: Vec<_> = (0..std::thread::available_parallelism().map_or(1, usize::from).min(8))
            .map(|_| scope.spawn(|| {
                let mut mine = Vec::new();
                loop {
                    let at = next.fetch_add(1, Ordering::Relaxed);
                    if at >= count {
                        return Ok::<_, E>(mine);
                    }
                    mine.push((at, work(at)?));
                }
            }))
            .collect();
        let mut all = Vec::new();
        for thread in threads {
            all.extend(thread.join().map_err(|_| E::from(invalid("a history worker panicked")))??);
        }
        Ok::<_, E>(all)
    })?;
    done.sort_by_key(|(at, _)| *at);
    Ok(done.into_iter().map(|(_, value)| value).collect())
}

fn git(repo: &Path, args: &[&str], input: &[u8]) -> Result<()> {
    let mut child = Command::new("git")
        .current_dir(repo)
        .args(args)
        .env_clear()
        .env("PATH", std::env::var_os("PATH").unwrap_or_default())
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(io)?;
    child.stdin.take().expect("a pipe").write_all(input).map_err(io)?;
    let output = child.wait_with_output().map_err(io)?;
    if output.status.success() {
        return Ok(());
    }
    Err(invalid(format!("git {}: {}", args[0], String::from_utf8_lossy(&output.stderr))))
}

fn object(value: Value) -> Map<String, Value> {
    value.as_object().expect("an object literal").clone()
}
fn invalid(reason: impl Into<String>) -> Error {
    Error::Invalid { reason: reason.into() }
}
fn io(error: std::io::Error) -> Error {
    invalid(error.to_string())
}
