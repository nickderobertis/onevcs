//! Spike harness: the onevcs reads the host's commands wait on, over synthetic history.
//!
//! `profile.rs` and `history.rs` are onepipeline's `tests/host_history/` at 8fa4fb86,
//! `history.rs` differing in where a branch forks; what is here is what this spike alone needs.
//!
//!   generate ROOT --sessions N              9 repositories, 45 undecided branches
//!   fixture ROOT [--beside HOME]            `onevcs_testing::recovery::HOST`, aged, with HOME's streams beside its own
//!   measure ROOT [--designs a,b] [--repeat N] [--asks N] [--threads N] [--each SCRIPT] [--binary PATH] [--home DIR] [--delay S] -- landings | <onevcs arguments>
//!   changes SCRATCH [--designs a,b]         what a process's second read says after another process writes
//!
//! `audit.py HOME` beside this prints the aggregates of a real state root the designs rest on.
//!
//! `measure` prints one JSON line a repeat: the profile record, what was opened and
//! started, the load, and a digest of the answer. `@branch` is an undecided branch.
//! `--home` measures over a copied state root whose `undecided.json` names the branches.

#![cfg(target_os = "linux")]

mod generate;
#[allow(dead_code)]
mod history;
#[allow(dead_code)]
mod profile;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command;

use onevcs::{EventKind, Landed};
use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};

const REPOSITORIES: usize = 9;
const UNDECIDED: usize = 45;

/// The undecided branches by repository.
type Plan = BTreeMap<String, Vec<String>>;

fn option(words: &[String], name: &str) -> Option<String> {
    let at = words.iter().position(|word| word == name)?;
    Some(words.get(at + 1).unwrap_or_else(|| panic!("{name} takes a value")).clone())
}

fn number(words: &[String], name: &str, otherwise: usize) -> usize {
    option(words, name).map_or(otherwise, |n| n.parse().expect("a whole number"))
}

fn object(value: Value) -> Map<String, Value> {
    value.as_object().expect("an object").clone()
}

fn shape(sessions: usize) -> history::HistoryShape {
    history::HistoryShape { repositories: REPOSITORIES, sessions, bytes_per_session: 17_000, undecided_branches: UNDECIDED, seed: 20_261_231 }
}

/// The history, and beside it one stream in ten that names no branch: 611 of a host's
/// 5,862 did, and an index has to look at each of those again.
fn generate(root: &Path, sessions: usize) -> history::History {
    let made = history::write(root, &shape(sessions)).expect("a history");
    history::side_by_side(sessions / 10, |at| {
        let identity = format!("github.com/synthetic/r{}", at % REPOSITORIES);
        let events: Vec<_> = (0..4).map(|n| (EventKind::ReleaseProbed, object(json!({"identity": identity, "target": "crate", "form": "script", "outcome": "released", "elapsed_ms": n, "version": "0.1.0"})))).collect();
        onevcs::testing::write_events(&made.home, &format!("releases-{at:06}"), &identity, &events)
    }).expect("the streams naming no branch");
    // The rewrite `history.rs` leaves in each checkout is a key no proof is reused under, so
    // every read would start git a real checkout's does not. Nothing here fetches.
    for at in 0..REPOSITORIES {
        let checkout = made.home.parent().expect("a root").join(format!("checkouts/r{at}"));
        let section = format!("url.{}/", made.home.parent().expect("a root").join("origins").display());
        assert!(Command::new("git").arg("-C").arg(checkout).args(["config", "--remove-section", &section]).status().expect("git").success());
    }
    let mut plan = Plan::new();
    for branch in &made.undecided {
        plan.entry(branch.repository.clone()).or_default().push(branch.branch.clone());
    }
    std::fs::write(made.home.join("undecided.json"), serde_json::to_vec(&plan).expect("json")).expect("a plan");
    made
}

fn plan(home: &Path) -> Plan {
    serde_json::from_slice(&std::fs::read(home.join("undecided.json")).expect("undecided.json")).expect("a plan")
}

/// The plan as `asks` reads, each of one repository: a view asks once a run and repository.
fn asked(plan: &Plan, asks: usize) -> Vec<(String, Vec<String>)> {
    let mut out: Vec<(String, Vec<String>)> = plan.iter().map(|(repo, branches)| (repo.clone(), branches.clone())).collect();
    while out.len() < asks {
        let most = (0..out.len()).max_by_key(|at| out[*at].1.len()).expect("a group");
        if out[most].1.len() < 2 {
            break;
        }
        let half = out[most].1.len() / 2;
        let rest = out[most].1.split_off(half);
        let repo = out[most].0.clone();
        out.push((repo, rest));
    }
    out
}

fn say(landed: &onevcs::Result<Landed>) -> &'static str {
    match landed {
        Ok(Landed::Yes { .. }) => "landed",
        Ok(Landed::InPart { .. }) => "in part",
        Ok(Landed::No { .. }) => "not landed",
        Ok(_) => "unknown",
        Err(_) => "refused",
    }
}

fn landings(asks: usize, threads: usize) {
    let home = PathBuf::from(std::env::var_os("ONEVCS_HOME").expect("ONEVCS_HOME"));
    let asks = asked(&plan(&home), asks);
    let (next, answers) = (std::sync::atomic::AtomicUsize::new(0), std::sync::Mutex::new(BTreeMap::new()));
    std::thread::scope(|scope| {
        for _ in 0..threads {
            scope.spawn(|| while let Some((repo, branches)) = asks.get(next.fetch_add(1, std::sync::atomic::Ordering::Relaxed)) {
                let references: Vec<&str> = branches.iter().map(String::as_str).collect();
                let read = onevcs::landing_statuses(&references, repo).expect("a landing read");
                for (branch, landed) in branches.iter().zip(read) {
                    answers.lock().expect("the answers").insert((repo.clone(), branch.clone()), format!("{landed:?}"));
                }
            });
        }
    });
    let answers = answers.into_inner().expect("the answers");
    println!("{answers:?}");
}

fn environment(home: &Path, design: &str) -> Vec<(String, String)> {
    let here = Path::new(env!("CARGO_MANIFEST_DIR")).join("examples/history_reads/gh");
    let mut env = vec![
        ("ONEVCS_HOME".into(), home.display().to_string()),
        ("ONEVCS_USAGE_DISABLE".into(), "1".into()),
        ("ONEVCS_SPIKE_LANDINGS".into(), if design == "served" { "kept".into() } else { design.to_owned() }),
        ("HISTORY_GH_LOG".into(), home.join("gh.log").display().to_string()),
    ];
    if design == "served" {
        env.push(("ONEVCS_SPIKE_RECOVERABLE".into(), "served".into()));
    }
    for key in ["PATH", "HOME", "ONEPIPELINE_NODE_SCRATCH_DIR", "TMPDIR"] {
        env.extend(std::env::var(key).ok().map(|value| (key.to_owned(), value)));
    }
    if std::env::var_os("HISTORY_REAL_GH").is_none() {
        env.push(("ONEVCS_GH".into(), here.display().to_string()));
    }
    env
}

fn measure(words: &[String], after: &[String]) {
    let home = option(words, "--home").map_or_else(|| PathBuf::from(&words[0]).join("home"), PathBuf::from);
    let home = std::fs::canonicalize(home).expect("the state root");
    let (asks, threads) = (number(words, "--asks", 26), number(words, "--threads", 1));
    let own = std::env::current_exe().expect("this program");
    let binary = option(words, "--binary").map_or_else(|| own.ancestors().nth(2).expect("a target directory").join("onevcs"), PathBuf::from);
    let first = || plan(&home).into_values().flatten().next().expect("an undecided branch");
    let args: Vec<String> = after.iter().map(|word| if word == "@branch" { first() } else { word.clone() }).collect();
    let scratch = std::env::temp_dir().join(format!("history-reads-{}", std::process::id()));
    let delay = option(words, "--delay").unwrap_or_else(|| "0".into());
    for design in option(words, "--designs").unwrap_or_else(|| "today".into()).split(',') {
        for _ in 0..number(words, "--repeat", 3) {
            let command = || {
                let mut command = match args[0].as_str() {
                    "landings" => {
                        let mut command = Command::new(&own);
                        command.args(["landings", "--asks", &asks.to_string(), "--threads", &threads.to_string()]);
                        command
                    }
                    _ => {
                        let mut command = Command::new(&binary);
                        command.args(&args);
                        command
                    }
                };
                command.env_clear().envs(environment(&home, design)).env("HISTORY_GH_DELAY", &delay).current_dir("/");
                command
            };
            let before = || if let Some(script) = option(words, "--each") {
                assert!(Command::new("sh").args(["-c", &script]).env("ONEVCS_HOME", &home).status().expect("sh").success(), "--each failed");
            };
            let log = home.join("gh.log");
            let _ = std::fs::remove_file(&log);
            let (record, counts, status) = profile::measure(&profile::Asked {
                label: after.join(" "),
                command: &command,
                before: &before,
                roots: vec![home.clone(), home.parent().expect("a parent").to_owned(), PathBuf::from(std::env::var_os("HOME").expect("HOME"))],
                scratch: scratch.clone(),
                loopback: Some(log),
                stdin: None,
            });
            let said = std::fs::read(scratch.join("output")).unwrap_or_default();
            let load = std::fs::read_to_string("/proc/loadavg").unwrap_or_default();
            println!("{}", json!({
                "design": design, "asks": asks, "threads": threads, "status": status, "load": load.split(' ').next(),
                "answer": format!("{:x}", Sha256::digest(&said))[..12], "record": record,
                "opened": counts.by_kind, "started": counts.programs,
            }));
            if status != 0 {
                eprintln!("{}", String::from_utf8_lossy(&said).chars().take(500).collect::<String>());
            }
        }
    }
    let _ = std::fs::remove_dir_all(&scratch);
}

/// Write to the history as another process does, while a reader holds its first answer.
fn write(home: &Path, what: &str) {
    let undecided = |index: usize| format!("work/undecided-{index:05}");
    let sessions = home.join("sessions");
    let token_of = |branch: &str| {
        std::fs::read_dir(&sessions).expect("sessions").find_map(|entry| {
            let document: Value = serde_json::from_slice(&std::fs::read(entry.ok()?.path()).ok()?).ok()?;
            (document["branch"] == branch).then(|| document["token"].as_str().expect("a token").to_owned())
        }).expect("the branch's session")
    };
    let identity = "github.com/synthetic/r0";
    let checkout = home.parent().expect("a root").join("checkouts/r0");
    let sha = String::from_utf8(Command::new("git").arg("-C").arg(checkout).args(["rev-parse", "main"]).output().expect("git").stdout).expect("text");
    let landing = |branch: &str| vec![(EventKind::MergeCompleted, object(json!({"identity": identity, "branch": branch, "sha": sha.trim()})))];
    let path = |token: &str| home.join("streams").join(format!("{token}.ndjson"));
    let rest = home.join("rest-of-line");
    match what {
        "append" => onevcs::testing::write_events(home, &token_of(&undecided(0)), identity, &landing(&undecided(0))).expect("an event"),
        "tear" | "tear-again" => {
            let branch = undecided(if what == "tear" { 9 } else { 36 });
            let token = token_of(&branch);
            let was = std::fs::metadata(path(&token)).expect("a stream").len() as usize;
            onevcs::testing::write_events(home, &token, identity, &landing(&branch)).expect("an event");
            let whole = std::fs::read(path(&token)).expect("a stream");
            let cut = was + (whole.len() - was) / 2;
            std::fs::write(&rest, &whole[cut..]).expect("the rest");
            std::fs::OpenOptions::new().write(true).open(path(&token)).expect("a stream").set_len(cut as u64).expect("a torn line");
        }
        "heal" => {
            use std::io::Write as _;
            let mut stream = std::fs::OpenOptions::new().append(true).open(path(&token_of(&undecided(9)))).expect("a stream");
            stream.write_all(&std::fs::read(&rest).expect("the rest")).expect("a whole line");
        }
        // What a writer does with a torn last line: it cuts the line off and writes its own.
        "write-over" => onevcs::testing::write_events(home, &token_of(&undecided(36)), identity, &landing(&undecided(36))).expect("an event"),
        "add" => onevcs::testing::write_events(home, "s-aaaaaaaaaaaa", identity, &landing(&undecided(18))).expect("a stream"),
        "add-unnamed" => onevcs::testing::write_events(home, "s-bbbbbbbbbbbb", identity, &[(EventKind::ReleaseProbed, object(json!({"identity": identity, "target": "crate", "form": "script", "outcome": "released", "elapsed_ms": 1, "version": "0.1.0"})))]).expect("a stream"),
        "name-it" => onevcs::testing::write_events(home, "s-bbbbbbbbbbbb", identity, &landing(&undecided(27))).expect("an event"),
        _ => panic!("no such write"),
    }
}

/// One process, read again after each write another process makes; beside each answer, what
/// a process that has read nothing answers under today's design.
fn changes(scratch: &Path, designs: &str) {
    let own = std::env::current_exe().expect("this program");
    for design in designs.split(',') {
        let root = scratch.join(design);
        let made = generate(&root, 600);
        let run = |verb: &str, design: &str| {
            let output = Command::new(&own).args([verb, "--steps"]).env_clear().envs(environment(&made.home, design)).output().expect("a reader");
            assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
            String::from_utf8(output.stdout).expect("text")
        };
        for settled in [false, true] {
            if settled {
                let _ = std::fs::remove_dir_all(&root);
                generate(&root, 600);
                std::thread::sleep(std::time::Duration::from_millis(2_500));
            }
            print!("{design}, files {}:\n{}", if settled { "older than 2 s" } else { "just written" }, run("steps", design));
        }
        std::fs::remove_dir_all(&root).expect("the history made here");
    }
}

fn steps() {
    let home = PathBuf::from(std::env::var_os("ONEVCS_HOME").expect("ONEVCS_HOME"));
    let own = std::env::current_exe().expect("this program");
    let repo = "github.com/synthetic/r0";
    let branches: Vec<String> = [0, 9, 18, 27, 36].iter().map(|at| format!("work/undecided-{at:05}")).collect();
    let references: Vec<&str> = branches.iter().map(String::as_str).collect();
    let read = || onevcs::landing_statuses(&references, repo).expect("a read").iter().map(say).collect::<Vec<_>>().join(", ");
    println!("  {:<12} {}", "first read", read());
    for what in ["append", "tear", "heal", "add", "add-unnamed", "name-it", "tear-again", "write-over"] {
        assert!(Command::new(&own).args(["write", what]).env("ONEVCS_HOME", &home).status().expect("a writer").success());
        let here = read();
        let fresh = Command::new(&own).arg("read-once").envs(environment(&home, "today")).output().expect("a reader");
        let fresh = String::from_utf8(fresh.stdout).expect("text");
        println!("  {what:<12} {here}  [{}]", if fresh.trim() == here { "as a fresh process" } else { "DIFFERS from a fresh process" });
    }
}

fn read_once() {
    let branches: Vec<String> = [0, 9, 18, 27, 36].iter().map(|at| format!("work/undecided-{at:05}")).collect();
    let references: Vec<&str> = branches.iter().map(String::as_str).collect();
    println!("{}", onevcs::landing_statuses(&references, "github.com/synthetic/r0").expect("a read").iter().map(say).collect::<Vec<_>>().join(", "));
}

fn main() {
    let mut words: Vec<String> = std::env::args().skip(1).collect();
    let after = words.iter().position(|word| word == "--").map(|at| words.split_off(at)[1..].to_vec()).unwrap_or_default();
    let verb = if words.is_empty() { String::new() } else { words.remove(0) };
    match verb.as_str() {
        "generate" => {
            let began = std::time::Instant::now();
            generate(Path::new(&words[0]), number(&words, "--sessions", 6_000));
            println!("generated in {:.1} s", began.elapsed().as_secs_f64());
        }
        "fixture" => {
            let root = Path::new(&words[0]);
            let fixture = onevcs_testing::recovery::build_host(root).expect("the recovery fixture");
            onevcs_testing::recovery::age_host(&fixture).expect("an aged fixture");
            // A host's streams beside it, of repositories this fixture does not register.
            if let Some(beside) = option(&words, "--beside") {
                for entry in std::fs::read_dir(Path::new(&beside).join("streams")).expect("the streams") {
                    let from = entry.expect("a stream").path();
                    std::fs::copy(&from, fixture.home.join("streams").join(from.file_name().expect("a name"))).expect("a copied stream");
                }
            }
            println!("{}", fixture.home.display());
        }
        "measure" => measure(&words, &after),
        "changes" => changes(Path::new(&words[0]), &option(&words, "--designs").unwrap_or_else(|| "today,remembered-set,indexed,kept".into())),
        "landings" => {
            landings(number(&words, "--asks", 26), number(&words, "--threads", 1));
            onevcs::spike::flush();
        }
        "steps" => steps(),
        "read-once" => read_once(),
        "write" => write(&PathBuf::from(std::env::var_os("ONEVCS_HOME").expect("ONEVCS_HOME")), &words[0]),
        _ => eprintln!("generate | fixture | measure | changes: see examples/history_reads/main.rs"),
    }
}
