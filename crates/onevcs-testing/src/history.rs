// llmlint: ignore[new_code_lands_in_a_project] AGENTS.md assigns onevcs-testing
// to onevcs's workspace targets through crateSource (crates/**/*), as its existing
// sources are owned; a second crate project would duplicate those workspace checks.
//! An `ONEVCS_HOME` holding a stated amount of history, for a workload that has to read one.
//!
//! The caller says how much; how onevcs stores it is onevcs's alone. Every record is written
//! through onevcs's own types and emitter (`onevcs::testing`), and every repository is a
//! real one made by git, so what reads the home is the real `onevcs` binary or library.
//!
//! What is fixed here rather than asked for is what a host's own history was found to hold:
//! a session's size is spread from under a kilobyte to megabytes around a median of 4.3 KB
//! and a mean of 17 KB, one session in twelve still has its record, one stream in ten names
//! no branch, every repository has a release on record, and an undecided branch forks no
//! more than 330 commits behind its base, so its own cost does not grow with sessions that
//! have nothing to do with it.

use std::collections::BTreeMap;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};

use onevcs::registry::{Checkout, Identity, Registry};
use onevcs::testing::{self, ObjectId, Ref, SessionSeed, Token};
use onevcs::{Error, EventKind, Result};
use serde_json::{json, Map, Value};

/// How much history to write.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HistoryShape {
    /// Registered identities, each a real local git repository.
    pub repositories: usize,
    /// Closed sessions with a recorded event stream, over those repositories.
    pub sessions: usize,
    /// Mean recorded bytes of one session; the spread around it is the generator's own.
    pub bytes_per_session: usize,
    /// Recorded branches whose landing no record settles.
    pub undecided_branches: usize,
    /// The same shape and seed record the same facts.
    pub seed: u64,
}

/// One branch whose landing no record settles, each with an open change request.
// llmlint: ignore[invalid_states_unrepresentable] the plan that asked for this generator fixes
// these fields and their types, which consumers in other repositories write against; every value
// is one this module made, through the checked types below.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HistoryBranch {
    /// The identity it belongs to, hosted in form: `github.com/synthetic/...`.
    pub repository: String,
    /// Its name.
    pub branch: String,
    /// The branch's commit.
    pub head: String,
    /// Its open change request's address.
    pub change_url: String,
    /// The session that opened it.
    pub session: String,
}

/// A history, where it was written.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct History {
    /// A complete `ONEVCS_HOME`. It holds absolute paths, so it is used where it was written.
    pub home: PathBuf,
    /// A Git configuration file routing the synthetic addresses to the local repositories,
    /// for a caller that must fetch: `GIT_CONFIG_GLOBAL` names it. No checkout carries the
    /// routing, because onevcs keeps no proof about a repository whose addresses are
    /// rewritten.
    pub git_config: PathBuf,
    /// The undecided branches.
    pub undecided: Vec<HistoryBranch>,
}

/// The host and owner of every synthetic identity.
const HOSTED: &str = "github.com/synthetic";

/// One session in this many still has its record; the rest left only their stream, as a
/// swept session does.
const RECORDED: usize = 12;

/// Beside every this many sessions' streams stands one that names no branch, so that one
/// stream in ten does.
const UNNAMED: usize = 9;

/// How far behind its base an undecided branch forks, at most.
const BEHIND: usize = 330;

/// How many of `repositories` have work in hand: under half of a host's do at once.
fn with_work(repositories: usize) -> usize {
    (repositories * 9).div_ceil(20)
}

struct Repository {
    key: String,
    alias: String,
    checkout: PathBuf,
    /// The base's commits, one for each landed session of this repository.
    landed: Vec<ObjectId>,
    /// The undecided branches' commits, in order.
    undecided: Vec<ObjectId>,
}

/// Write a history of `shape` under `root`, which must be empty or absent.
///
/// # Errors
///
/// For a shape no history has — no repository, or more undecided branches than sessions to
/// have opened them — a root that holds something, and a repository or a file that could not
/// be written.
pub fn write(root: &Path, shape: &HistoryShape) -> Result<History> {
    if shape.repositories == 0 || shape.undecided_branches > shape.sessions {
        return Err(invalid(
            "a history needs a repository, and a session for each undecided branch",
        ));
    }
    if root.exists() && std::fs::read_dir(root).map_err(io)?.next().is_some() {
        return Err(invalid(format!(
            "history root {} must be empty",
            root.display()
        )));
    }
    std::fs::create_dir_all(root).map_err(io)?;
    let root = std::fs::canonicalize(root).map_err(io)?;
    let home = root.join("home");
    std::fs::create_dir_all(&home).map_err(io)?;
    let git_config = root.join("git-config");
    std::fs::write(
        &git_config,
        format!(
            "[url \"{}/\"]\n\tinsteadOf = https://{HOSTED}/\n",
            root.join("origins").display()
        ),
    )
    .map_err(io)?;
    let rules = home.join("rules.yml");
    std::fs::write(
        &rules,
        "version: 1\nrules: []\ndefault: {publication: change-direct, approvals: none}\n",
    )
    .map_err(io)?;
    std::fs::write(
        home.join("releases.yml"),
        "version: 1\nrules: []\ndefault:\n  targets:\n    - {name: crate, style: human-step, \
         action: cut the release by hand}\n  default_target: crate\n",
    )
    .map_err(io)?;

    let repositories = side_by_side(shape.repositories, |index| {
        repository(&root, &git_config, shape, index)
    })?;
    let mut registry = Registry {
        version: testing::registry_version(),
        identities: BTreeMap::new(),
        checkouts: BTreeMap::new(),
        rules: Some(rules),
    };
    for repository in &repositories {
        registry.identities.insert(
            repository.key.clone(),
            Identity::new(repository.key.clone(), "true"),
        );
        registry.checkouts.insert(
            repository.alias.clone(),
            Checkout {
                path: repository.checkout.clone(),
                identity: repository.key.clone(),
            },
        );
    }
    testing::write_registry(&home, &registry)?;

    let mut rng = Rng::new(shape.seed);
    let sizes = sizes(shape, &mut rng);
    let seeds: Vec<u64> = sizes.iter().map(|_| rng.next()).collect();
    side_by_side(shape.sessions, |index| {
        Session::of(shape, &repositories, index)?.write(
            &root,
            &home,
            sizes[index],
            Rng::new(seeds[index]),
        )
    })?;
    side_by_side(shape.sessions.div_ceil(UNNAMED), |index| {
        unnamed(&home, &repositories[index % shape.repositories], index)
    })?;
    side_by_side(shape.repositories, |index| {
        released(&home, &repositories[index])
    })?;
    Ok(History {
        home,
        git_config,
        undecided: (0..shape.undecided_branches)
            .map(|index| {
                let session = Session::of(shape, &repositories, index)?;
                Ok(HistoryBranch {
                    repository: session.repository.key.clone(),
                    change_url: session.change_url(),
                    head: session.commit.as_str().to_owned(),
                    branch: session.branch.to_string(),
                    session: session.token.to_string(),
                })
            })
            .collect::<Result<_>>()?,
    })
}

/// Each session's bytes: the spread of a host's, scaled to the mean asked for and dealt out
/// in no order.
fn sizes(shape: &HistoryShape, rng: &mut Rng) -> Vec<usize> {
    let count = shape.sessions as f64;
    let mut spread: Vec<f64> = (0..shape.sessions)
        .map(|at| spread((at as f64 + 0.5) / count))
        .collect();
    for at in (1..spread.len()).rev() {
        spread.swap(at, rng.below(at as u64 + 1) as usize);
    }
    let scale = shape.bytes_per_session as f64 * count / spread.iter().sum::<f64>();
    spread
        .into_iter()
        .map(|bytes| (bytes * scale) as usize)
        .collect()
}

/// A session's bytes at quantile `u`, before the shape's mean is applied: an aggregate of
/// one host's 5,856 streams.
fn spread(u: f64) -> f64 {
    const AT: [(f64, f64); 7] = [
        (0.0, 700.0),
        (0.1, 883.0),
        (0.5, 4_344.0),
        (0.9, 29_937.0),
        (0.99, 203_509.0),
        (0.9995, 1_500_000.0),
        (1.0, 5_885_056.0),
    ];
    let next = AT
        .iter()
        .position(|(q, _)| u <= *q)
        .unwrap_or(AT.len() - 1)
        .max(1);
    let ((q0, a), (q1, b)) = (AT[next - 1], AT[next]);
    (a.ln() + (b.ln() - a.ln()) * (u - q0) / (q1 - q0)).exp()
}

/// One checkout and its bare origin: `main` with a commit for each landed session, and each
/// undecided branch one commit off it, never merged.
fn repository(
    root: &Path,
    git_config: &Path,
    shape: &HistoryShape,
    index: usize,
) -> Result<Repository> {
    let git = |args: &[&str], input: &[u8]| git(root, git_config, index, args, input);
    let alias = format!("r{index}");
    let origin = root.join("origins").join(format!("{alias}.git"));
    let checkout = checkout_of(root, index);
    std::fs::create_dir_all(&checkout).map_err(io)?;
    git(&["init", "-q", "-b", "main"], b"")?;
    git(
        &[
            "init",
            "-q",
            "--bare",
            "-b",
            "main",
            &origin.to_string_lossy(),
        ],
        b"",
    )?;
    git(
        &[
            "remote",
            "add",
            "origin",
            &format!("https://{HOSTED}/{alias}.git"),
        ],
        b"",
    )?;
    let landings = (shape.undecided_branches..shape.sessions)
        .filter(|at| at % shape.repositories == index)
        .count();
    let mut import = Import::default();
    // Its own first commit, so that no two repositories hold one commit between them.
    import.commit("main", None, &format!("seed-{alias}"));
    for at in 0..landings {
        import.commit("main", Some(at + 1), &format!("landed-{at}"));
    }
    let fork = landings - (landings / 2).min(BEHIND) + 1;
    let in_hand = |at: &usize| at % with_work(shape.repositories) == index;
    for at in (0..shape.undecided_branches).filter(in_hand) {
        import.commit(&undecided(at), Some(fork), &format!("undecided-{at}"));
    }
    let marks = root.join(format!("marks-{index}"));
    git(
        &[
            "fast-import",
            "--quiet",
            &format!("--export-marks={}", marks.display()),
        ],
        &import.stream,
    )?;
    let mut commits: BTreeMap<usize, ObjectId> = BTreeMap::new();
    for line in std::fs::read_to_string(&marks).map_err(io)?.lines() {
        let (at, sha) = line
            .trim_start_matches(':')
            .split_once(' ')
            .and_then(|(mark, sha)| Some((mark.parse().ok()?, ObjectId::parse(sha)?)))
            .ok_or_else(|| invalid("git wrote a mark that names no commit"))?;
        commits.insert(at, sha);
    }
    if !commits.keys().copied().eq(1..=import.commits) {
        return Err(invalid("git did not mark every commit it was handed"));
    }
    std::fs::remove_file(&marks).map_err(io)?;
    git(&["push", "-q", "origin", "--all"], b"")?;
    git(
        &[
            "symbolic-ref",
            "refs/remotes/origin/HEAD",
            "refs/remotes/origin/main",
        ],
        b"",
    )?;
    git(&["reset", "-q", "--hard", "main"], b"")?;
    // The repository's first commit is mark 1; its landings follow, and then the undecided.
    let undecided = commits.split_off(&(landings + 2)).into_values().collect();
    let landed = commits.into_values().skip(1).collect();
    Ok(Repository {
        key: format!("{HOSTED}/{alias}"),
        alias,
        checkout,
        landed,
        undecided,
    })
}

fn checkout_of(root: &Path, index: usize) -> PathBuf {
    root.join("checkouts").join(format!("r{index}"))
}

fn undecided(index: usize) -> String {
    format!("work/undecided-{index:05}")
}

/// A `git fast-import` stream, one file added by each commit, marked from 1 in order.
#[derive(Default)]
struct Import {
    stream: Vec<u8>,
    commits: usize,
}

impl Import {
    fn commit(&mut self, branch: &str, from: Option<usize>, file: &str) {
        self.commits += 1;
        let mark = self.commits;
        let subject = format!("feat: {file}");
        let body = format!("{file}\n").repeat(8);
        let from = from.map_or_else(String::new, |from| format!("from :{from}\n"));
        let when = 1_700_000_000 + mark;
        self.stream.extend(
            format!(
                "commit refs/heads/{branch}\nmark :{mark}\ncommitter Fixture \
                 <fixture@example.invalid> {when} +0000\ndata {}\n{subject}\n{from}M 100644 \
                 inline src/{file}.txt\ndata {}\n{body}\n",
                subject.len(),
                body.len(),
            )
            .into_bytes(),
        );
    }
}

/// One closed session: the work it did, and whether that landed.
struct Session<'r> {
    index: usize,
    repository: &'r Repository,
    token: Token,
    branch: Ref,
    /// The branch's own commit where it is undecided, and the one it landed as otherwise.
    commit: ObjectId,
    undecided: bool,
    recorded: bool,
}

type Event = (EventKind, Map<String, Value>);

impl<'r> Session<'r> {
    fn of(shape: &HistoryShape, repositories: &'r [Repository], index: usize) -> Result<Self> {
        let undecided = index < shape.undecided_branches;
        let busy = with_work(shape.repositories);
        let repository = &repositories[match undecided {
            true => index % busy,
            false => index % shape.repositories,
        }];
        // An odd multiplier moves every index of a 48-bit range to one of its own.
        let token = (index as u64 + 1).wrapping_mul(0x9E37_79B9_7F4B) & 0xFFFF_FFFF_FFFF;
        let branch = match undecided {
            true => self::undecided(index),
            false => format!("work/landed-{index:05}"),
        };
        Ok(Session {
            index,
            repository,
            token: Token::try_from(format!("s-{token:012x}")).map_err(invalid)?,
            branch: Ref::try_from(branch).map_err(invalid)?,
            commit: match undecided {
                true => repository.undecided[index / busy].clone(),
                false => repository.landed[(index - shape.undecided_branches) / shape.repositories]
                    .clone(),
            },
            undecided,
            recorded: undecided || index.is_multiple_of(RECORDED),
        })
    }

    fn change_url(&self) -> String {
        format!("https://{}/pull/{}", self.repository.key, self.index + 1)
    }

    /// Write its stream at about `bytes`, and its record where it kept one.
    fn write(&self, root: &Path, home: &Path, bytes: usize, mut rng: Rng) -> Result<()> {
        let run = root.join("sessions").join(&*self.token);
        let (clone, worktree) = (run.join("clone"), run.join("worktree"));
        let (mut events, closing) = self.opened_and_closed(&clone, &worktree, bytes);
        // What one record of a host's streams weighs beside its payload — and never where the
        // history is written, or the same seed would record other facts somewhere else.
        let envelope = 205 + self.repository.key.len();
        let here = root.to_string_lossy();
        let weigh = |event: &Event| {
            let payload = serde_json::to_string(&event.1).unwrap_or_default();
            envelope + payload.replace(&*here, "").len()
        };
        let mut weight: usize = events.iter().chain(&closing).map(weigh).sum();
        while weight + envelope < bytes {
            let next = self.watched(&mut rng);
            weight += weigh(&next);
            events.push(next);
        }
        events.extend(closing);
        testing::write_events(home, &self.token, &self.repository.key, &events)?;
        if !self.recorded {
            return Ok(());
        }
        testing::write_session(
            home,
            &SessionSeed {
                token: self.token.clone(),
                identity: self.repository.key.clone(),
                alias: self.repository.alias.clone(),
                branch: self.branch.clone(),
                checkout: self.repository.checkout.clone(),
                clone,
                worktree,
                state: onevcs::Lifecycle::Closed,
                labels: BTreeMap::from([("launcher".into(), "synthetic".into())]),
            },
        )
    }

    /// The events every session of its kind records, and the ones it ends with.
    fn opened_and_closed(
        &self,
        clone: &Path,
        worktree: &Path,
        bytes: usize,
    ) -> (Vec<Event>, Vec<Event>) {
        let (key, checkout) = (&self.repository.key, &self.repository.checkout);
        let (token, branch, commit) = (&*self.token, &*self.branch, self.commit.as_str());
        let mut events = vec![
            event(
                EventKind::Fetch,
                json!({"remote": "origin", "checkout": checkout}),
            ),
            event(
                EventKind::SessionOpened,
                json!({
                    "token": token, "identity": key, "branch": branch, "base": "main",
                    "worktree": worktree, "clone": clone, "execution_checkout": checkout,
                    "publication_checkout": checkout, "placement": {"kind": "run-root"},
                    "continued": false,
                    "base_merge": {"decision": "skipped", "because": "the branch is new"},
                }),
            ),
        ];
        // The smallest sessions of a host landed straight onto their base.
        let proposed = self.undecided || bytes > 2_500;
        if proposed {
            let mut push = json!({
                "branch": branch, "remote": "origin", "accepted": true, "output": "",
                "truncated": false,
            });
            if self.undecided {
                push["head"] = json!(commit);
            }
            events.push(event(EventKind::Push, push));
            events.push(event(
                EventKind::ChangeOpened,
                json!({
                    "url": self.change_url(), "host": "github",
                    "id": (self.index + 1).to_string(), "base": "main", "author": "fixture",
                }),
            ));
        }
        let mut closing = Vec::new();
        if !self.undecided {
            closing.push(match proposed {
                true => event(
                    EventKind::ChangeMerged,
                    json!({"url": self.change_url(), "sha": commit, "closes": []}),
                ),
                false => event(
                    EventKind::MergeCompleted,
                    json!({"identity": key, "sha": commit, "closes": []}),
                ),
            });
        }
        closing.push(event(
            EventKind::SessionClosed,
            json!({"token": token, "branch": branch}),
        ));
        (events, closing)
    }

    /// One of the records that fill a stream while its work is watched, in the mix of a
    /// host's: checks over half of them, then release probes and review reads.
    fn watched(&self, rng: &mut Rng) -> Event {
        match rng.below(66) {
            0..=36 => event(
                EventKind::ChangeCheck,
                json!({
                    "name": format!("check-{}", rng.below(12)), "required": true,
                    "status": "completed", "from_status": "in_progress",
                    "conclusion": "success", "state": "success",
                    "started_at": "2026-10-01T00:00:00Z",
                    "completed_at": "2026-10-01T00:04:00Z", "url": self.change_url(),
                }),
            ),
            37..=52 => event(
                EventKind::ReleaseProbed,
                probed(&self.repository.key, rng.below(900), rng.below(90)),
            ),
            _ => event(
                EventKind::ReviewCommentsRead,
                json!({
                    "change_url": self.change_url(), "count": rng.below(4), "unchanged": true,
                    "marker_digest": format!("{:064x}", rng.next()),
                    "cost": {"graphql_points": 1, "rest_requests": 0},
                }),
            ),
        }
    }
}

fn probed(identity: &str, elapsed_ms: u64, minor: u64) -> Value {
    json!({
        "identity": identity, "target": "crate", "form": "script", "outcome": "released",
        "elapsed_ms": elapsed_ms, "version": format!("0.{minor}.0"),
    })
}

/// A stream that says nothing of any branch, as a release probe's own does.
fn unnamed(home: &Path, repository: &Repository, index: usize) -> Result<()> {
    let events: Vec<Event> = (0..4)
        .map(|nth| event(EventKind::ReleaseProbed, probed(&repository.key, nth, 1)))
        .collect();
    testing::write_events(
        home,
        &format!("probes-{index:06}"),
        &repository.key,
        &events,
    )
}

/// The release on record that carried the repository's first landing.
fn released(home: &Path, repository: &Repository) -> Result<()> {
    let Some(landing) = repository.landed.first() else {
        return Ok(());
    };
    testing::write_release(home, &repository.key, "crate", landing.as_str(), "0.1.0")
}

fn event(kind: EventKind, payload: Value) -> Event {
    match payload {
        Value::Object(payload) => (kind, payload),
        _ => unreachable!("every payload here is an object literal"),
    }
}

/// `work` for each of `0..count` over a few threads, answered in order.
fn side_by_side<T: Send>(count: usize, work: impl Fn(usize) -> Result<T> + Sync) -> Result<Vec<T>> {
    let next = AtomicUsize::new(0);
    let workers = std::thread::available_parallelism()
        .map_or(1, usize::from)
        .min(8);
    let mut done = std::thread::scope(|scope| {
        let threads: Vec<_> = (0..workers)
            .map(|_| {
                scope.spawn(|| {
                    let mut mine = Vec::new();
                    loop {
                        let at = next.fetch_add(1, Ordering::Relaxed);
                        if at >= count {
                            return Ok(mine);
                        }
                        mine.push((at, work(at)?));
                    }
                })
            })
            .collect();
        let mut all: Vec<(usize, T)> = Vec::with_capacity(count);
        for thread in threads {
            all.extend(
                thread
                    .join()
                    .map_err(|_| invalid("a history worker panicked"))??,
            );
        }
        Ok::<_, Error>(all)
    })?;
    done.sort_by_key(|(at, _)| *at);
    Ok(done.into_iter().map(|(_, value)| value).collect())
}

/// Run git in the checkout at `index`, with no configuration but the history's own.
fn git(root: &Path, git_config: &Path, index: usize, args: &[&str], input: &[u8]) -> Result<()> {
    let mut child = Command::new("git")
        .current_dir(checkout_of(root, index))
        .args(args)
        .env_clear()
        .env("PATH", std::env::var_os("PATH").unwrap_or_default())
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", git_config)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(io)?;
    let written = child.stdin.take().map(|mut stdin| stdin.write_all(input));
    let output = child.wait_with_output().map_err(io)?;
    if !output.status.success() {
        return Err(invalid(format!(
            "git {} failed: {}",
            args[0],
            String::from_utf8_lossy(&output.stderr)
        )));
    }
    written.transpose().map_err(io).map(|_| ())
}

/// A small generator of its own (SplitMix64), so that a seed means the same facts whatever
/// a dependency's next release does.
struct Rng(u64);

impl Rng {
    fn new(seed: u64) -> Self {
        Self(seed ^ 0x9E37_79B9_7F4A_7C15)
    }

    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut mixed = self.0;
        mixed = (mixed ^ (mixed >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        mixed = (mixed ^ (mixed >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        mixed ^ (mixed >> 31)
    }

    /// A number below `bound`, which is above zero.
    fn below(&mut self, bound: u64) -> u64 {
        self.next() % bound
    }
}

fn invalid(reason: impl Into<String>) -> Error {
    Error::Invalid {
        reason: reason.into(),
    }
}

fn io(error: std::io::Error) -> Error {
    invalid(error.to_string())
}
