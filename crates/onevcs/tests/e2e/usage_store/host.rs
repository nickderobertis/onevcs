//! What the usage-report journeys run against: a store written by the real `record()`, CI
//! artifacts built from one, and the GitHub those artifacts are listed and downloaded from.

// llmlint: ignore-file[e2e_not_mocked] the one program this stands in for is `gh`, at the
// seam the contract names for it, because the gate these journeys run in is offline and
// holds no credential. `usage_store.rs` says in full what stays real.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::io::Write as _;
use std::path::{Path, PathBuf};

use onevcs_usage::{
    Ci, Cost, CostBasis, CostUnit, Credential, Kind, Outcome, RateLimit, RateLimitKind,
    RateLimitSource, Record,
};
use serde_json::{json, Value};
use sha2::Digest as _;
use time::format_description::well_known::Rfc3339;
use time::OffsetDateTime;

use super::reading::{agree, shape};
use crate::support::onevcs;
use crate::usage::desk::Answer;

pub const HOUR: i64 = 3600;
pub const DAY: i64 = 24 * HOUR;
/// What this machine is called in every record and report.
pub const MACHINE: &str = "workbench";

pub fn now() -> i64 {
    OffsetDateTime::now_utc().unix_timestamp()
}

/// `at` as GitHub writes a time.
fn github_stamp(at: i64) -> String {
    OffsetDateTime::from_unix_timestamp(at)
        .expect("a time")
        .format(&Rfc3339)
        .expect("a stamp")
}

/// `at` as the store and a report write a time, to the millisecond.
pub fn stamp(at: i64) -> String {
    github_stamp(at).replace('Z', ".000Z")
}

/// One token a journey's calls are made with.
#[derive(Debug, Clone, Copy)]
pub struct Token {
    name: &'static str,
    pub kind: &'static str,
}

pub const fn token(name: &'static str, kind: &'static str) -> Token {
    Token { name, kind }
}

pub const fn pat(name: &'static str) -> Token {
    token(name, "classic-pat")
}

impl Token {
    /// The token itself, which no file or output may hold.
    pub fn value(self) -> String {
        format!("stand-in-token-{}", self.name)
    }

    pub fn fingerprint(self) -> String {
        sha2::Sha256::digest(self.value())
            .iter()
            .take(4)
            .map(|byte| format!("{byte:02x}"))
            .collect()
    }

    fn credential(self) -> Credential {
        Credential {
            fingerprint: self.fingerprint().try_into().expect("a fingerprint"),
            token_type: self.kind.to_owned(),
        }
    }
}

/// One answered, counted REST call by `onevcs` for `onepipeline`, carrying no reading.
pub fn call(token: Token, at: OffsetDateTime) -> Record {
    Record {
        schema_version: onevcs_usage::SCHEMA_VERSION,
        at,
        machine: MACHINE.to_owned(),
        tool: "onevcs".to_owned(),
        tool_version: "0.0.0".to_owned(),
        caller: "onepipeline".to_owned(),
        kind: Kind::Rest,
        method: "GET".to_owned(),
        route: "/repos/{owner}/{repo}/pulls".to_owned(),
        operation: None,
        repository: Some("acme/alpha".to_owned()),
        status: Some(200),
        outcome: Outcome::Answered,
        ambiguous: false,
        rate_limit_kind: None,
        cost: Cost {
            unit: CostUnit::Requests,
            amount: 1,
            basis: CostBasis::Counted,
        },
        credential: Some(token.credential()),
        rate_limit: None,
        duration_ms: Some(40),
        ci: None,
        manager_session: None,
        labels: BTreeMap::new(),
        labels_truncated: false,
        labels_removed: 0,
        fields_truncated: false,
    }
}

/// `n` calls evenly over `from..to`, each edited by what it is.
pub fn calls(
    token: Token,
    n: usize,
    (from, to): (i64, i64),
    edit: impl Fn(usize, &mut Record),
) -> Vec<Record> {
    let begin = OffsetDateTime::from_unix_timestamp(from).expect("a time");
    (0..n)
        .map(|at| {
            let into = (to - from) * 1000 * at as i64 / n as i64;
            let mut record = call(token, begin + time::Duration::milliseconds(into));
            edit(at, &mut record);
            record
        })
        .collect()
}

/// A charged reading of a 5,000-request `core` window.
pub fn core(used: u32, reset: i64) -> RateLimit {
    reading("core", 5000, used, reset)
}

pub fn reading(resource: &str, limit: u32, used: u32, reset: i64) -> RateLimit {
    RateLimit {
        resource: resource.to_owned(),
        limit,
        remaining: limit.saturating_sub(used),
        used,
        reset: reset.try_into().expect("a reset"),
        source: RateLimitSource::Charged,
    }
}

/// `n` calls whose readings climb one a call, the last of them reading `top`.
pub fn climbing(
    token: Token,
    n: usize,
    span: (i64, i64),
    top: &RateLimit,
    edit: impl Fn(usize, &mut Record),
) -> Vec<Record> {
    calls(token, n, span, |at, record| {
        let behind = (n - 1 - at) as u32;
        record.rate_limit = Some(RateLimit {
            used: top.used - behind,
            remaining: top.remaining + behind,
            ..top.clone()
        });
        edit(at, record);
    })
}

/// A 404 whose response this call's tool could not read a limit off.
pub fn refused(record: &mut Record) {
    record.outcome = Outcome::Refused;
    record.status = Some(404);
    record.rate_limit = None;
}

pub fn rate_limited(record: &mut Record, kind: RateLimitKind) {
    record.outcome = Outcome::RateLimited;
    record.status = Some(403);
    record.rate_limit_kind = Some(kind);
    record.cost = Cost {
        unit: CostUnit::Requests,
        amount: 0,
        basis: CostBasis::NotRun,
    };
}

pub fn graphql(record: &mut Record, points: u32, basis: CostBasis) {
    record.kind = Kind::Graphql;
    record.method = "POST".to_owned();
    record.route = "/graphql".to_owned();
    record.repository = None;
    record.cost = Cost {
        unit: CostUnit::Points,
        amount: points,
        basis,
    };
}

pub fn by(record: &mut Record, tool: &str, caller: &str) {
    record.tool = tool.to_owned();
    record.caller = caller.to_owned();
}

/// Writes `records` to the store at `root` as a process started with `env` writes them.
/// Only safe because `cargo nextest` gives each test its own process.
pub fn keep(root: &Path, env: &[(&str, &str)], records: &[Record]) {
    for name in [
        onevcs_usage::LABELS_ENV,
        onevcs_usage::MANAGER_SESSION_ENV,
        onevcs_usage::DISABLE_ENV,
        "CLAUDE_CODE_SESSION_ID",
        "CLAUDE_SESSION_ID",
        "CODEX_THREAD_ID",
        "CODEX_SESSION_ID",
    ] {
        std::env::remove_var(name);
    }
    std::env::set_var(onevcs_usage::DIR_ENV, root);
    for (name, value) in env {
        std::env::set_var(name, value);
    }
    records.iter().for_each(onevcs_usage::record);
    for (name, _) in env {
        std::env::remove_var(name);
    }
}

/// Lays the store at `from` down at `to` as if it had been written `days` earlier: its hour
/// files under that day, and every time their records hold that much before.
///
/// `record()` puts a record this old in a file of its own, so a store that was written to at
/// the time can only be laid out, in the files the contract names.
fn age(from: &Path, to: &Path, days: i64) {
    let by = time::Duration::days(days);
    for file in tree(&from.join("records")) {
        let name = file.file_name().expect("a file's name");
        let written = file.parent().and_then(Path::file_name).expect("its day");
        let format = time::macros::format_description!("[year]-[month]-[day]");
        let written = time::Date::parse(&written.to_string_lossy(), format).expect("a day");
        // llmlint: ignore-block[tests_mirror_real_usage] the thresholds are days long and the binary has no clock to hand it, so what `record()` itself wrote is laid down under its earlier day with only its times changed.
        let day = to
            .join("records")
            .join((written - by).format(format).expect("a day"));
        std::fs::create_dir_all(&day).expect("an earlier day");
        let mut aged = std::fs::OpenOptions::new()
            .append(true)
            .create(true)
            .open(day.join(name))
            .expect("an earlier hour");
        for line in std::fs::read_to_string(&file).expect("records").lines() {
            let mut record: Record = serde_json::from_str(line).expect("a record");
            record.at -= by;
            if let Some(reading) = &mut record.rate_limit {
                reading.reset -= u32::try_from(days * DAY).expect("a time before this one");
            }
            let line = serde_json::to_string(&record).expect("a record") + "\n";
            aged.write_all(line.as_bytes()).expect("a record");
        }
        // llmlint: ignore-end[tests_mirror_real_usage]
    }
}

/// Every record of the store at `root`, in the order they were written.
pub fn records_in(root: &Path) -> Vec<Record> {
    let epoch = OffsetDateTime::UNIX_EPOCH;
    let ever = epoch + time::Duration::days(365 * 200);
    onevcs_usage::read(root, epoch, ever)
        .collect::<Result<_, _>>()
        .expect("every record reads")
}

/// One CI job instance of `repository`.
pub fn job(repository: &str, name: &str, run_id: &str) -> Ci {
    Ci {
        repository: repository.to_owned(),
        workflow: "ci.yml".to_owned(),
        job: name.to_owned(),
        run_id: run_id.to_owned(),
        run_attempt: "1".to_owned(),
        instance: String::new(),
        runner_os: "Linux".to_owned(),
    }
}

/// An artifact as GitHub lists and serves it.
#[derive(Debug, Clone)]
pub struct Artifact {
    pub id: u64,
    pub name: String,
    pub created: i64,
    /// `None` where GitHub states none.
    pub expires: Option<i64>,
    gone: bool,
    archive: Option<Vec<u8>>,
}

impl Artifact {
    /// What a job's `records` are kept in, uploaded at `created`.
    pub fn of(id: u64, ci: &Ci, mut records: Vec<Record>, created: i64) -> Self {
        for record in &mut records {
            record.machine = format!("runner-{}", ci.job);
            record.ci = Some(ci.clone());
        }
        let store = tempfile::tempdir().expect("a job's store");
        keep(store.path(), &[], &records);
        Self::left_in(id, store.path(), created)
    }

    /// What a job left in its own `store`, uploaded at `created`.
    pub fn left_in(id: u64, store: &Path, created: i64) -> Self {
        let records = records_in(store);
        let ci = records[0].ci.as_ref().expect("a job's record");
        let at = |record: &Record| record.at.unix_timestamp();
        let first = records.iter().map(at).min().expect("a first call");
        let last = records.iter().map(at).max().expect("a last call");
        let name = Self::instance_name(&ci.run_id, &ci.job, &ci.instance, (first, last));
        Self {
            archive: Some(zipped(store)),
            ..Self::named(id, &name, created)
        }
    }

    /// One that holds nothing anybody should ask for.
    pub fn named(id: u64, name: &str, created: i64) -> Self {
        Self {
            id,
            name: name.to_owned(),
            created,
            expires: Some(now() + 30 * 24 * HOUR),
            gone: false,
            archive: None,
        }
    }

    /// The name the contract gives the artifact of a job's first attempt.
    pub fn job_name(run: &str, job: &str, span: (i64, i64)) -> String {
        Self::instance_name(run, job, "", span)
    }

    /// The same of one instance of a matrix job, or of a job with none where it is empty.
    fn instance_name(run: &str, job: &str, instance: &str, (first, last): (i64, i64)) -> String {
        let documented = crate::support::documented_usage_artifact_name();
        let (name, optional) = documented.split_once('[').expect("an optional part");
        let optional = optional.strip_suffix(']').expect("it ends the name");
        let named = if instance.is_empty() { "" } else { optional };
        format!("{name}{named}")
            .replace("<first>", &first.to_string())
            .replace("<last>", &last.to_string())
            .replace("<run_id>", run)
            .replace("<run_attempt>", "1")
            .replace("<job>", job)
            .replace("<instance>", instance)
    }

    pub fn holding(mut self, archive: &[u8]) -> Self {
        self.archive = Some(archive.to_vec());
        self
    }

    /// The one hour's file its records are in, by the name the archive gives it.
    pub fn hour(&self) -> (String, Vec<u8>) {
        let archive = self.archive.as_deref().expect("a job's records");
        let mut archive = zip::ZipArchive::new(std::io::Cursor::new(archive)).expect("an archive");
        assert_eq!(archive.len(), 1, "one hour's records");
        let mut file = archive.by_index(0).expect("an entry");
        let name = file.name().expect("a name").into_owned();
        let mut lines = Vec::new();
        std::io::copy(&mut file, &mut lines).expect("its lines");
        (name, lines)
    }

    /// The same records, each hour's file compressed as a store's are once old.
    pub fn compressed(self) -> Self {
        let (name, lines) = self.hour();
        self.holding(&archive(&format!("{name}.gz"), &gzip(&lines)))
    }

    /// The artifact a job of `days` earlier left, its records as long before.
    fn aged(&self, days: i64) -> Self {
        let mut name = self.name.splitn(5, '-');
        let mut part = || name.next().expect("a part of an artifact's name");
        let (github, usage) = (part(), part());
        let mut earlier = || part().parse::<i64>().expect("a time") - days * DAY;
        let (first, last) = (earlier(), earlier());
        let rest = part();
        let store = tempfile::tempdir().expect("a job's store");
        let archive = std::io::Cursor::new(self.archive.as_deref().expect("a job's records"));
        zip::ZipArchive::new(archive)
            .expect("an archive")
            .extract(store.path())
            .expect("its files");
        let aged = tempfile::tempdir().expect("the store of an earlier job");
        age(store.path(), aged.path(), days);
        Self {
            name: format!("{github}-{usage}-{first}-{last}-{rest}"),
            created: self.created - days * DAY,
            archive: Some(zipped(aged.path())),
            ..self.clone()
        }
    }

    pub fn expired(mut self) -> Self {
        self.expires = Some(now() - HOUR);
        self.gone = true;
        self
    }

    /// GitHub states no time it lets the artifact go.
    pub fn without_expiry(mut self) -> Self {
        self.expires = None;
        self
    }

    fn listed(&self) -> Value {
        let template = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/usage-windows/artifact.json");
        let template = std::fs::read_to_string(template).expect("the recorded artifact");
        let mut listed: Value = serde_json::from_str(&template).expect("an artifact is JSON");
        listed["id"] = self.id.into();
        listed["name"] = self.name.clone().into();
        listed["expired"] = self.gone.into();
        listed["created_at"] = github_stamp(self.created).into();
        listed["expires_at"] = self.expires.map(github_stamp).into();
        listed
    }
}

pub fn gzip(contents: &[u8]) -> Vec<u8> {
    let mut packed = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
    packed.write_all(contents).expect("compressed");
    packed.finish().expect("compressed")
}

/// An archive of one entry.
pub fn archive(name: &str, contents: &[u8]) -> Vec<u8> {
    archive_of(&[(name, contents)])
}

pub fn archive_of(entries: &[(&str, &[u8])]) -> Vec<u8> {
    let mut archive = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    for (name, contents) in entries {
        archive
            .start_file(*name, zip::write::SimpleFileOptions::default())
            .expect("an entry");
        archive.write_all(contents).expect("the entry's bytes");
    }
    archive.finish().expect("an archive").into_inner()
}

fn zipped(store: &Path) -> Vec<u8> {
    let mut archive = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    let options = zip::write::SimpleFileOptions::default();
    for day in children(&store.join("records")) {
        for file in children(&day) {
            let name = file.strip_prefix(store).expect("a path in the store");
            archive
                .start_file(name.to_string_lossy(), options)
                .expect("an entry");
            archive
                .write_all(&std::fs::read(&file).expect("a record file"))
                .expect("the entry's bytes");
        }
    }
    archive.finish().expect("an archive").into_inner()
}

fn children(directory: &Path) -> Vec<PathBuf> {
    let mut paths: Vec<PathBuf> = std::fs::read_dir(directory)
        .map(|entries| {
            entries
                .map(|entry| entry.expect("an entry").path())
                .collect()
        })
        .unwrap_or_default();
    paths.sort();
    paths
}

/// Every file under `directory`.
pub fn tree(directory: &Path) -> Vec<PathBuf> {
    children(directory)
        .into_iter()
        .flat_map(|path| {
            if path.is_dir() {
                tree(&path)
            } else {
                vec![path]
            }
        })
        .collect()
}

/// Gives `path` the permissions `mode`.
pub fn permit(path: &Path, mode: u32) {
    let permissions = std::os::unix::fs::PermissionsExt::from_mode(mode);
    std::fs::set_permissions(path, permissions).expect("its permissions");
}

/// The program `ONEVCS_GH` names. `gh auth token` answers as `gh` does: the environment's
/// token where one is set, else the one it holds for the account. `gh api` serves the
/// response routed for the path, `user` by whose token asks. It writes every request down as
/// it arrives, and drops the connection on one with nothing routed, answering nothing. Two
/// reports of `Desk::both_at_once` each wait there for the other, so both have found the
/// same lookup due before either sends it, and GitHub is then slow to answer anything. On a
/// desk of [`Desk::shows_its_requests`] it prints what real `gh` does under `GH_DEBUG=api`,
/// a refusal's status in place of the one captured.
const DOUBLE: &str = r#"#!/bin/sh
dir="$(dirname "$0")/.."
if [ "$1" = auth ]; then
  [ "$2" = token ] || { echo "stand-in: gh auth $2 asks GitHub" >&2; exit 1; }
  if [ -d "$dir/meet" ]; then
    : > "$dir/meet/$$"
    tries=0
    while [ "$(ls "$dir/meet" | wc -l)" -lt 2 ] && [ $tries -lt 100 ]; do
      sleep 0.1; tries=$((tries + 1))
    done
  fi
  if [ -n "$GH_TOKEN$GITHUB_TOKEN" ]; then echo "${GH_TOKEN:-$GITHUB_TOKEN}"; exit 0; fi
  cat "$dir/accounts/${6:-active}" 2>/dev/null || { echo "no oauth token found" >&2; exit 1; }
  exit 0
fi
for arg in "$@"; do last="$arg"; done
printf '%s\n' "$last" >> "$dir/served"
if [ "$last" = user ]; then
  answer="$dir/users/$GH_TOKEN"
else
  answer="$dir/responses/$(printf '%s' "$last" | tr '/?&=' '____')"
fi
case "$GH_DEBUG" in
  *api*)
    case "$last" in */zip) shown=download ;; *) shown=rest-query ;; esac
    status=200
    if [ -f "$answer.refusal" ]; then
      shown=rest-query status="$(sed 's/.*HTTP \([0-9]*\).*/\1/' "$answer.refusal")"
    fi
    path="$(printf '%s' "$last" | sed 's/[&|]/\\&/g')"
    [ ! -f "$dir/debug/$shown" ] \
      || sed "s|{path}|/$path|; s|^< HTTP/2.0 200 OK|< HTTP/2.0 $status .|" "$dir/debug/$shown" >&2
    ;;
esac
[ -d "$dir/meet" ] && sleep 1
if [ ! -f "$answer" ]; then
  echo "error connecting to api.github.com" >&2
  exit 1
fi
cat "$answer"
if [ -f "$answer.refusal" ]; then cat "$answer.refusal" >&2; exit 1; fi
"#;

/// The library [`Desk::with_ends_discarded`] loads, compiled once for this test binary:
/// `rustc` rather than a cargo target for the reason `inherited_pipes.rs` gives for its own
/// helper.
fn ends_discarded() -> PathBuf {
    const NAME: &str = "ends_discarded.library";
    static BUILT: std::sync::OnceLock<tempfile::TempDir> = std::sync::OnceLock::new();
    let built = BUILT.get_or_init(|| {
        let directory = tempfile::tempdir().expect("a scratch directory for the library");
        let source = directory.path().join("ends_discarded.rs");
        std::fs::write(&source, include_str!("ends_discarded.rs")).expect("its source");
        let compiled = std::process::Command::new("rustc")
            .args(["--edition", "2021", "--crate-type", "cdylib"])
            .args(["-C", "debuginfo=0", "-o"])
            .arg(directory.path().join(NAME))
            .arg(&source)
            .output()
            .expect("rustc must be on PATH — the suite runs under the toolchain that provides it");
        assert!(
            compiled.status.success(),
            "the library must compile:\n{}",
            String::from_utf8_lossy(&compiled.stderr)
        );
        directory
    });
    built.path().join(NAME)
}

/// One machine, its store and the GitHub it reaches.
pub struct Desk {
    dir: tempfile::TempDir,
    /// Everything any report printed, to be searched for a token.
    printed: RefCell<String>,
    /// The variables each report runs with.
    env: RefCell<BTreeMap<String, String>>,
    /// What GitHub lists for each repository.
    listed: RefCell<BTreeMap<String, Vec<Vec<Artifact>>>>,
}

impl Desk {
    pub fn new() -> Self {
        let dir = tempfile::tempdir().expect("a desk");
        for name in ["bin", "responses", "users", "accounts", "home"] {
            std::fs::create_dir_all(dir.path().join(name)).expect("a directory");
        }
        let program = dir.path().join("bin/gh");
        std::fs::write(&program, DOUBLE).expect("the double");
        permit(&program, 0o755);
        Self {
            dir,
            printed: RefCell::default(),
            env: RefCell::default(),
            listed: RefCell::default(),
        }
    }

    pub fn path(&self) -> &Path {
        self.dir.path()
    }

    pub fn store(&self) -> PathBuf {
        self.path().join("home/usage")
    }

    pub fn keep(&self, records: &[Record]) {
        keep(&self.store(), &[], records);
    }

    /// The same, as they were written `days` ago: `records` hold times that much later.
    pub fn keep_aged(&self, days: i64, records: &[Record]) {
        let recent = tempfile::tempdir().expect("a store of this moment");
        keep(recent.path(), &[], records);
        age(recent.path(), &self.store(), days);
    }

    /// This machine and the GitHub it reaches, had all of it happened `days` earlier.
    pub fn aged(&self, days: i64) -> Self {
        let aged = Self::new();
        aged.env.replace(self.env.borrow().clone());
        age(&self.store(), &aged.store(), days);
        // llmlint: ignore-block[tests_mirror_real_usage] the same machine, so what it looked up is still known: the lookup journeys hold the binary to writing these files, and looking up again would change the request counts being compared.
        for owner in tree(&self.store().join("owners")) {
            let to = aged.store().join("owners");
            std::fs::create_dir_all(&to).expect("an owners directory");
            std::fs::copy(&owner, to.join(owner.file_name().expect("a name"))).expect("an owner");
        }
        // llmlint: ignore-end[tests_mirror_real_usage]
        for (repository, pages) in &*self.listed.borrow() {
            let pages: Vec<Vec<Artifact>> = pages
                .iter()
                .map(|page| page.iter().map(|artifact| artifact.aged(days)).collect())
                .collect();
            aged.lists(repository, &pages);
        }
        aged
    }

    /// Sets a variable every later report runs with.
    pub fn set(&self, name: &str, value: &str) {
        self.env
            .borrow_mut()
            .insert(name.to_owned(), value.to_owned());
    }

    pub fn unset(&self, name: &str) {
        self.env.borrow_mut().remove(name);
    }

    /// Records `login` as the account `token` belongs to, as an earlier lookup left it.
    // llmlint: ignore[tests_mirror_real_usage] the file is the stored shape the contract fixes and the lookup journeys hold the binary to writing; a real lookup here would change the request counts these journeys assert.
    pub fn knows(&self, token: Token, id: u64, login: &str) {
        self.owner_file(
            token,
            &json!({
                "schema_version": 1,
                "state": "known",
                "account": {"id": id, "login": login},
                "attempts": 1,
                "last_attempt_at": stamp(now() - 48 * HOUR),
            }),
        );
    }

    pub fn owner_file(&self, token: Token, holding: &Value) {
        let owners = self.store().join("owners");
        std::fs::create_dir_all(&owners).expect("an owners directory");
        std::fs::write(self.owner_path(token), format!("{holding}\n")).expect("an owner file");
    }

    pub fn owner_path(&self, token: Token) -> PathBuf {
        self.store()
            .join("owners")
            .join(format!("{}.json", token.fingerprint()))
    }

    pub fn owner(&self, token: Token) -> Value {
        read_json(&self.owner_path(token))
    }

    /// Signs `gh` in to `login` with `token`.
    pub fn signed_in(&self, login: &str, token: Token) {
        self.signed_in_at(&self.path().join(".config/gh"), login, token);
    }

    /// The same, with `gh`'s configuration in `config`.
    pub fn signed_in_at(&self, config: &Path, login: &str, token: Token) {
        std::fs::create_dir_all(config).expect("gh's configuration");
        std::fs::write(
            config.join("hosts.yml"),
            format!("github.com:\n    users:\n        {login}:\n    git_protocol: https\n    user: {login}\n"),
        )
        .expect("hosts.yml");
        let held = self.path().join("accounts").join(login);
        std::fs::write(held, token.value()).expect("the token gh holds");
    }

    /// Signs `gh` in to an account of its own for each of `tokens`.
    pub fn signed_in_to_each(&self, tokens: &[Token]) {
        let mut hosts = "github.com:\n    users:\n".to_owned();
        for token in tokens {
            self.signed_in(token.name, *token);
            hosts.push_str(&format!("        {}:\n", token.name));
        }
        let listed = self.path().join(".config/gh/hosts.yml");
        std::fs::write(listed, hosts).expect("hosts.yml");
    }

    /// GitHub answers `GET /user` with `token` by naming an account.
    pub fn names(&self, token: Token, id: u64, login: &str) {
        self.answers_user(
            token,
            200,
            &json!({"login": login, "id": id, "type": "User"}),
        );
    }

    pub fn answers_user(&self, token: Token, status: u16, body: &Value) {
        let path = self.path().join("users").join(token.value());
        self.answer(&path, status, "", &body.to_string());
    }

    fn answer(&self, path: &Path, status: u16, headers: &str, body: &str) {
        let refusal = PathBuf::from(format!("{}.refusal", path.display()));
        let _ = std::fs::remove_file(&refusal);
        std::fs::write(path, format!("HTTP/2.0 {status} .\n{headers}\r\n{body}")).expect("a route");
        if status >= 400 {
            std::fs::write(refusal, format!("gh: refused (HTTP {status})\n")).expect("a refusal");
        }
    }

    fn route(&self, request: &str) -> PathBuf {
        let name = request.replace(['/', '?', '&', '='], "_");
        self.path().join("responses").join(name)
    }

    /// Serves `repository`'s artifacts as these pages, and each one's archive.
    pub fn lists(&self, repository: &str, pages: &[Vec<Artifact>]) {
        self.listed
            .borrow_mut()
            .insert(repository.to_owned(), pages.to_vec());
        let total: usize = pages.iter().map(Vec::len).sum();
        let listing = format!("repos/{repository}/actions/artifacts");
        for (at, page) in pages.iter().enumerate() {
            let query = |number: usize| match number {
                1 => "per_page=100".to_owned(),
                number => format!("per_page=100&page={number}"),
            };
            let next = if at + 1 < pages.len() {
                let next = query(at + 2);
                format!(
                    "Link: <https://api.github.com/{listing}?{next}>; rel=\"next\", \
                     <https://api.github.com/{listing}?{}>; rel=\"last\"\r\n",
                    query(pages.len())
                )
            } else {
                String::new()
            };
            let body = json!({
                "total_count": total,
                "artifacts": page.iter().map(Artifact::listed).collect::<Vec<_>>(),
            });
            let path = self.route(&format!("{listing}?{}", query(at + 1)));
            self.answer(&path, 200, &next, &body.to_string());
            for artifact in page {
                if let Some(archive) = &artifact.archive {
                    let zip = self.route(&format!("{listing}/{}/zip", artifact.id));
                    std::fs::write(zip, archive).expect("an archive");
                }
            }
        }
    }

    /// GitHub answers `request` with a body of this text.
    pub fn answers(&self, request: &str, body: &str) {
        self.answer(&self.route(request), 200, "", body);
    }

    /// GitHub refuses `request` with `status`.
    pub fn refuses(&self, request: &str, status: u16, headers: &str, message: &str) {
        let body = json!({ "message": message }).to_string();
        self.answer(&self.route(request), status, headers, &body);
    }

    /// `gh` succeeds at `request` printing `text`, with no status line.
    pub fn prints(&self, request: &str, text: &str) {
        std::fs::write(self.route(request), text).expect("a route");
    }

    /// Writes down that `token`'s last lookup was made `hours` ago.
    pub fn looked_up_hours_ago(&self, token: Token, hours: i64) {
        let mut held = self.owner(token);
        held["last_attempt_at"] = stamp(now() - hours * HOUR).into();
        // llmlint: ignore[tests_mirror_real_usage] the rule is an hour long and the binary has no clock to hand it, so only the time of the attempt it wrote itself is changed.
        self.owner_file(token, &held);
    }

    /// Registers `repository` the way an operator does, over a real checkout.
    pub fn registers(&self, repository: &str) {
        self.registers_from("github.com", repository);
    }

    /// The same, its origin on `host`.
    pub fn registers_from(&self, host: &str, repository: &str) {
        let checkout = self.path().join("src").join(repository);
        std::fs::create_dir_all(&checkout).expect("a checkout");
        let made = std::process::Command::new("git")
            .args(["init", "--quiet", "--initial-branch=main"])
            .current_dir(&checkout)
            .status()
            .expect("git runs");
        assert!(made.success(), "git made {}", checkout.display());
        self.onevcs()
            .arg("register")
            .arg(&checkout)
            .args(["--origin", &format!("https://{host}/{repository}.git")])
            .assert()
            .success();
    }

    /// Runs `first`, a line of shell, before each of `gh`'s own answers.
    pub fn before_each_answer(&self, first: &str) {
        let wrapper = self.path().join("bin/wrapped");
        let script = format!("#!/bin/sh\n{first}\nexec \"$(dirname \"$0\")/gh\" \"$@\"\n");
        std::fs::write(&wrapper, script).expect("a wrapper");
        permit(&wrapper, 0o755);
        self.set("ONEVCS_GH", &wrapper.display().to_string());
    }

    /// `gh` shows its requests under `GH_DEBUG=api`, in the lines real `gh` printed of a
    /// listing and of a download.
    pub fn shows_its_requests(&self) {
        let debug = self.path().join("debug");
        std::fs::create_dir(&debug).expect("a directory");
        for (name, path) in [
            (
                "rest-query",
                "/repos/acme/alpha/pulls?state=closed&per_page=1&head=acme:nope",
            ),
            (
                "download",
                "/repos/acme/alpha/actions/artifacts/17287432466/zip",
            ),
        ] {
            let shown = Answer::captured(name, OffsetDateTime::now_utc()).debug();
            assert!(shown.contains(path), "{name} asks for {path}");
            std::fs::write(debug.join(name), shown.replace(path, "{path}")).expect("its lines");
        }
    }

    /// Every record this machine's store holds, in the order they were written.
    pub fn records(&self) -> Vec<Record> {
        records_in(&self.store())
    }

    /// Every request GitHub has served since the last time this was asked.
    pub fn served(&self) -> Vec<String> {
        let log = self.path().join("served");
        let served = std::fs::read_to_string(&log).unwrap_or_default();
        let _ = std::fs::remove_file(log);
        served.lines().map(str::to_owned).collect()
    }

    /// The real binary with only the variables this desk names.
    pub fn onevcs(&self) -> assert_cmd::Command {
        let mut command = onevcs();
        command
            .env_clear()
            .env("PATH", std::env::var_os("PATH").unwrap_or_default())
            .env("HOME", self.path())
            .env("ONEVCS_HOME", self.path().join("home"))
            .env("ONEVCS_GH", self.path().join("bin/gh"))
            .env(onevcs_usage::MACHINE_ENV, MACHINE)
            .envs(self.env.borrow().iter())
            .current_dir(self.path());
        if let Some(profile) = std::env::var_os("LLVM_PROFILE_FILE") {
            command.env("LLVM_PROFILE_FILE", profile);
        }
        command
    }

    /// `onevcs usage report` with `args`, started by `launcher`: a program and what it is
    /// told before the command it goes on to run, or nothing to start it as it is.
    pub fn launched(&self, launcher: &[&str], args: &[&str]) -> std::process::Command {
        let report = self.onevcs();
        let mut words = launcher.iter().map(std::ffi::OsStr::new);
        let mut command = match words.next() {
            Some(program) => {
                let mut command = std::process::Command::new(program);
                command.args(words).arg(report.get_program());
                command
            }
            None => std::process::Command::new(report.get_program()),
        };
        command
            .env_clear()
            .envs(
                report
                    .get_envs()
                    .filter_map(|(name, value)| Some((name, value?))),
            )
            .current_dir(self.path())
            .args(["usage", "report"])
            .args(args);
        command
    }

    /// The same report from a process whose system discards how its children end, so `gh`
    /// runs to its end and that end cannot be read.
    pub fn with_ends_discarded(&self, args: &[&str]) -> std::process::Command {
        let loaded = if cfg!(target_vendor = "apple") {
            "DYLD_INSERT_LIBRARIES"
        } else {
            "LD_PRELOAD"
        };
        // With no launcher between: macOS takes that variable from any program of its own.
        let mut command = self.launched(&[], args);
        command.env(loaded, ends_discarded());
        command
    }

    /// What `onevcs usage report` prints, as a person reads it.
    pub fn human(&self, args: &[&str]) -> String {
        let output = self
            .onevcs()
            .args(["usage", "report"])
            .args(args)
            .output()
            .expect("the binary runs");
        let stdout = String::from_utf8(output.stdout).expect("UTF-8");
        let stderr = String::from_utf8(output.stderr).expect("UTF-8");
        assert!(output.status.success(), "{args:?} answers: {stderr}");
        self.printed.borrow_mut().push_str(&(stderr + &stdout));
        stdout
    }

    /// The JSON answer, holding no field the contract does not spell.
    pub fn json(&self, args: &[&str]) -> Value {
        let args: Vec<&str> = args.iter().copied().chain(["--json"]).collect();
        let answer: Value = serde_json::from_str(&self.human(&args)).expect("the answer is JSON");
        let spelled = shape(&crate::support::documented_usage("report"));
        let unspelled: Vec<String> = shape(&answer).difference(&spelled).cloned().collect();
        assert_eq!(unspelled, [""; 0], "fields docs/contract.md does not spell");
        answer
    }

    /// The JSON answer, once the human one has been held to the same figures.
    pub fn report(&self, args: &[&str]) -> Value {
        let answer = self.json(args);
        agree(&answer, &self.human(args));
        answer
    }

    /// Two reports over one token, both asking `gh` for it at once.
    pub fn both_at_once(&self, args: &[&str]) -> Vec<Value> {
        std::fs::create_dir(self.path().join("meet")).expect("a meeting place");
        std::thread::scope(|scope| {
            let running: Vec<_> = (0..2)
                .map(|_| {
                    let mut command = self.onevcs();
                    command.args(["usage", "report", "--json"]).args(args);
                    scope.spawn(move || command.output().expect("the binary runs"))
                })
                .collect();
            running
                .into_iter()
                .map(|one| serde_json::from_slice(&one.join().expect("a report").stdout))
                .collect::<Result<_, _>>()
                .expect("each report is JSON")
        })
    }

    /// Holds every file of the store and everything printed to no token's value.
    pub fn holds_no_token(&self) {
        let printed = self.printed.borrow().clone();
        assert!(!printed.contains("stand-in-token"), "{printed}");
        let kept = tree(&self.path().join("home"));
        assert!(!kept.is_empty(), "there is a store to search");
        for file in kept {
            let bytes = std::fs::read(&file).expect("a stored file");
            let text = String::from_utf8_lossy(&bytes);
            assert!(!text.contains("stand-in-token"), "{}", file.display());
        }
    }
}

pub fn read_json(path: &Path) -> Value {
    let text =
        std::fs::read_to_string(path).unwrap_or_else(|error| panic!("{}: {error}", path.display()));
    serde_json::from_str(&text).expect("a stored file is JSON")
}
