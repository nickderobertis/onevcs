//! What the recording journeys run against: a machine with a `gh` on its `PATH`, what that
//! `gh` answers, and the usage store its requests are recorded in.

// llmlint: ignore-file[e2e_not_mocked] the one program this stands in for is the GitHub CLI,
// whose other end is GitHub itself: the gate these journeys run in is offline and holds no
// credential. Its debug output is what real `gh` printed (`tests/fixtures/gh-debug/`), and
// the shim, the binary, the store and the report are real.

use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::OnceLock;

use assert_cmd::cargo::CommandCargoExt as _;
#[cfg(unix)]
use serde_json::json;
use serde_json::Value;
#[cfg(unix)]
use sha2::Digest as _;
use time::format_description::well_known::Rfc2822;
use time::macros::{format_description, offset};
use time::OffsetDateTime;

/// What this machine is called in every record.
pub const MACHINE: &str = "workbench";
/// The token the stand-in holds, of the kind `gh auth login` gives.
pub const HELD: &str = "gho_stand-in-held-token";

const SUFFIX: &str = std::env::consts::EXE_SUFFIX;

#[cfg(unix)]
/// The response `gh api --include` prints of a body.
pub fn included(body: &str) -> String {
    format!("HTTP/2.0 200 OK\r\nContent-Type: application/json\r\n\r\n{body}")
}

#[cfg(unix)]
pub fn fingerprint(token: &str) -> String {
    let digest = sha2::Sha256::digest(token);
    digest[..4].iter().map(|b| format!("{b:02x}")).collect()
}

/// The stand-in, compiled once for this test binary: `rustc` rather than a cargo target for
/// the reason `inherited_pipes.rs` gives for its own helper.
fn stand_in() -> PathBuf {
    static BUILT: OnceLock<tempfile::TempDir> = OnceLock::new();
    let built = BUILT.get_or_init(|| {
        let directory = tempfile::tempdir().expect("a scratch directory for the stand-in");
        let source = directory.path().join("gh_debug.rs");
        std::fs::write(&source, include_str!("../programs/gh_debug.rs")).expect("its source");
        let compiled = Command::new("rustc")
            .args(["--edition", "2021", "-C", "debuginfo=0", "-o"])
            .arg(directory.path().join(format!("gh{SUFFIX}")))
            .arg(&source)
            .output()
            .expect("rustc must be on PATH — the suite runs under the toolchain that provides it");
        assert!(
            compiled.status.success(),
            "the stand-in must compile:\n{}",
            String::from_utf8_lossy(&compiled.stderr)
        );
        directory
    });
    built.path().join(format!("gh{SUFFIX}"))
}

/// What the stand-in answers one kind of call with.
#[derive(Debug, Clone, Default)]
pub struct Answer {
    files: Vec<(&'static str, Vec<u8>)>,
}

impl Answer {
    /// The debug output real `gh` printed, committed as `tests/fixtures/gh-debug/<name>.txt`,
    /// as if its requests were sent at `at`.
    pub fn captured(name: &str, at: OffsetDateTime) -> Self {
        let file = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/gh-debug")
            .join(format!("{name}.txt"));
        let text = std::fs::read_to_string(&file)
            .unwrap_or_else(|error| panic!("{}: {error}", file.display()))
            .replace("\r\n", "\n");
        let served = at + time::Duration::seconds(1);
        let kept = at - time::Duration::hours(20);
        // As `gh` writes a moment: its own offset, the fraction's trailing zeros left off.
        let local = at.to_offset(offset!(-6));
        let fraction = format!("{:09}", local.nanosecond());
        let seconds = format_description!("[year]-[month]-[day] [hour]:[minute]:[second]");
        let sent = format!(
            "{}.{} -0600 CST m=+0.119176199",
            local.format(seconds).expect("a time"),
            fraction.trim_end_matches('0'),
        );
        let stamp = |at: OffsetDateTime| {
            at.to_offset(offset!(UTC))
                .format(&Rfc2822)
                .expect("a date")
                .replace("+0000", "GMT")
        };
        let text = text
            .replace("{at}", &sent)
            .replace("{date}", &stamp(served))
            .replace("{date-of-cache}", &stamp(kept))
            .replace("{reset}", &resets_at(at).to_string())
            .replace("{reset-of-cache}", &resets_at(kept).to_string());
        Self::default().with("debug", text)
    }

    pub fn with(mut self, file: &'static str, holding: impl Into<Vec<u8>>) -> Self {
        self.files.push((file, holding.into()));
        self
    }

    #[cfg(unix)]
    /// The same, with `from` in its debug output replaced.
    pub fn saying(mut self, from: &str, to: &str) -> Self {
        for (_, debug) in self.files.iter_mut().filter(|(name, _)| *name == "debug") {
            let text = String::from_utf8(std::mem::take(debug)).expect("debug output is UTF-8");
            assert!(text.contains(from), "the debug output says {from:?}");
            *debug = text.replace(from, to).into_bytes();
        }
        self
    }

    #[cfg(unix)]
    /// The same, its response's body replaced.
    pub fn answering(self, body: &str) -> Self {
        let debug = self.debug();
        let (head, response) = debug.split_once("\n< ").expect("a response");
        let (headers, _) = response.split_once("\n\n").expect("a body");
        let (_, took) = debug.rsplit_once("\n* Request took ").expect("an end");
        let pretty: Value = serde_json::from_str(body).expect("a JSON body");
        let body = serde_json::to_string_pretty(&pretty).expect("JSON");
        let text = format!("{head}\n< {headers}\n\n{body}\n\n* Request took {took}");
        Self {
            files: self
                .files
                .into_iter()
                .filter(|(name, _)| *name != "debug")
                .collect(),
        }
        .with("debug", text)
    }

    #[cfg(unix)]
    pub fn debug(&self) -> String {
        let debug = self.files.iter().find(|(name, _)| *name == "debug");
        String::from_utf8(debug.map(|(_, text)| text.clone()).unwrap_or_default())
            .expect("debug output is UTF-8")
    }
}

#[cfg(unix)]
/// `at` as a record writes it, to the millisecond.
fn stamp(at: OffsetDateTime) -> String {
    let millis =
        format_description!("[year]-[month]-[day]T[hour]:[minute]:[second].[subsecond digits:3]Z");
    at.format(millis).expect("a time")
}

/// When the window an answer sent at `at` reads resets.
pub fn resets_at(at: OffsetDateTime) -> i64 {
    at.unix_timestamp() + 1800
}

/// A stand-in and everything beside it.
#[derive(Debug)]
pub struct StandIn {
    directory: PathBuf,
}

impl StandIn {
    pub fn at(directory: PathBuf) -> Self {
        std::fs::create_dir_all(directory.join("bin")).expect("a directory");
        std::fs::create_dir_all(directory.join("answers")).expect("a directory");
        let it = Self { directory };
        std::fs::copy(stand_in(), it.program()).expect("the stand-in");
        std::fs::write(it.directory.join("token"), HELD).expect("the token it holds");
        it
    }

    pub fn bin(&self) -> PathBuf {
        self.directory.join("bin")
    }

    pub fn program(&self) -> PathBuf {
        self.bin().join(format!("gh{SUFFIX}"))
    }

    /// Answers a call whose arguments hold `asked` with `answer`.
    pub fn answers(&self, asked: &str, answer: &Answer) {
        let answers = self.directory.join("answers");
        let number = std::fs::read_dir(&answers).expect("its answers").count();
        let into = answers.join(format!("{number:03}"));
        std::fs::create_dir(&into).expect("an answer");
        std::fs::write(into.join("match"), asked).expect("what it answers");
        for (name, holding) in &answer.files {
            std::fs::write(into.join(name), holding).expect("a part of it");
        }
    }

    /// Answers every call with `answer`, and forgets what it answered before.
    #[cfg(unix)]
    pub fn answers_only(&self, answer: &Answer) {
        let answers = self.directory.join("answers");
        std::fs::remove_dir_all(&answers).expect("what it answered");
        std::fs::create_dir(&answers).expect("a directory");
        self.answers("", answer);
    }

    fn lines(&self, log: &str) -> Vec<String> {
        let text = std::fs::read_to_string(self.directory.join(log)).unwrap_or_default();
        text.lines().map(str::to_owned).collect()
    }

    /// Every invocation there has been, by its arguments.
    pub fn calls(&self) -> Vec<String> {
        self.lines("calls")
    }

    /// Every request there has been, as `METHOD path`.
    pub fn requests(&self) -> Vec<String> {
        self.lines("requests")
    }

    #[cfg(unix)]
    pub fn file(&self, name: &str) -> PathBuf {
        self.directory.join(name)
    }
}

/// One machine: a real `gh`, which is the stand-in, and a directory for the shim before it.
#[derive(Debug)]
pub struct Desk {
    dir: tempfile::TempDir,
    pub gh: StandIn,
    /// When every answer of [`Desk::captured`] was sent, to the nanosecond `gh` writes.
    pub at: OffsetDateTime,
}

impl Desk {
    pub fn new() -> Self {
        let dir = tempfile::tempdir().expect("a desk");
        std::fs::create_dir(dir.path().join("home")).expect("a directory");
        let now = OffsetDateTime::now_utc() - time::Duration::seconds(5);
        Self {
            gh: StandIn::at(dir.path().join("real")),
            at: now.replace_nanosecond(494_720_890).expect("a nanosecond"),
            dir,
        }
    }

    pub fn path(&self, name: &str) -> PathBuf {
        self.dir.path().join(name)
    }

    /// Where the shim is installed: neither it nor what it is in is there before that.
    pub fn shims(&self) -> PathBuf {
        self.path("tools").join("shim")
    }

    pub fn captured(&self, name: &str) -> Answer {
        Answer::captured(name, self.at)
    }

    /// Runs `program` on this machine, with no variable but the ones a login has.
    pub fn command(&self, program: impl AsRef<std::ffi::OsStr>) -> Command {
        let mut command = Command::new(program);
        self.settle(&mut command);
        command.env("ONEVCS_HOME", self.path("home"));
        command
    }

    /// This build's own `onevcs`.
    pub fn onevcs(&self) -> Command {
        let mut command = Command::cargo_bin("onevcs").expect("the binary must be built");
        self.settle(&mut command);
        command.env("ONEVCS_HOME", self.path("home"));
        command
    }

    fn settle(&self, command: &mut Command) {
        let inherited = std::env::var_os("PATH").unwrap_or_default();
        let path = [self.shims(), self.gh.bin()]
            .into_iter()
            .chain(std::env::split_paths(&inherited));
        command
            .env_clear()
            .env("PATH", std::env::join_paths(path).expect("a PATH"))
            .env("HOME", self.dir.path())
            .env(onevcs_usage::MACHINE_ENV, MACHINE)
            .current_dir(self.dir.path());
        for name in [
            "LLVM_PROFILE_FILE",
            "SystemRoot",
            "ComSpec",
            "PATHEXT",
            "TEMP",
            "TMP",
        ] {
            if let Some(value) = std::env::var_os(name) {
                command.env(name, value);
            }
        }
        if cfg!(windows) {
            command.env("USERPROFILE", self.dir.path());
        }
    }

    /// Installs the shim where `PATH` finds it first, as a person does.
    pub fn installs_the_shim(&self) {
        let installed = self
            .onevcs()
            .args(["usage", "shim", "install", "--dir"])
            .arg(self.shims())
            .output()
            .expect("the binary runs");
        assert!(installed.status.success(), "{installed:?}");
    }

    /// The installed shim, started the way anything that found it on `PATH` starts it.
    pub fn shim(&self, arguments: &[&str]) -> Command {
        let name = if cfg!(windows) { "gh.cmd" } else { "gh" };
        let mut command = self.command(self.shims().join(name));
        command.args(arguments).stdin(Stdio::null());
        command
    }

    #[cfg(unix)]
    /// The real `gh`, by its absolute path.
    pub fn past_the_shim(&self, arguments: &[&str]) -> Command {
        let mut command = self.command(self.gh.program());
        command.args(arguments).stdin(Stdio::null());
        command
    }

    pub fn store(&self) -> PathBuf {
        self.path("home").join("usage")
    }

    /// Every record in the store, as the JSON it is kept as.
    pub fn records(&self) -> Vec<Value> {
        records_in(&self.store())
    }

    /// Empties the store of records.
    pub fn forgets(&self) {
        let _ = std::fs::remove_dir_all(self.store().join("records"));
    }

    #[cfg(unix)]
    /// What every record of one request sent by [`Desk::captured`]'s clock says, with `fields`
    /// over it.
    pub fn record(&self, fields: &Value) -> Value {
        let mut record = json!({
            "schema_version": 1,
            "at": stamp(self.at),
            "machine": MACHINE,
            "tool": "onevcs-gh",
            "tool_version": env!("CARGO_PKG_VERSION"),
            "caller": this_program(),
            "kind": "rest",
            "method": "GET",
            "route": null,
            "operation": null,
            "repository": null,
            "status": 200,
            "outcome": "answered",
            "ambiguous": false,
            "rate_limit_kind": null,
            "cost": {"unit": "requests", "amount": 1, "basis": "counted"},
            "credential": {"fingerprint": fingerprint(HELD), "type": "oauth"},
            "rate_limit": null,
            "duration_ms": null,
            "ci": null,
            "manager_session": null,
            "labels": {},
            "labels_truncated": false,
            "labels_removed": 0,
            "fields_truncated": false,
        });
        for (key, value) in fields.as_object().expect("fields") {
            assert!(record.get(key).is_some(), "{key} is a key of a record");
            record[key] = value.clone();
        }
        record
    }

    #[cfg(unix)]
    /// A reading of the window an answer sent by this desk's clock is in.
    pub fn reading(&self, resource: &str, limit: u32, used: u32) -> Value {
        json!({
            "resource": resource,
            "limit": limit,
            "remaining": limit - used,
            "used": used,
            "reset": resets_at(self.at),
            "source": "charged",
        })
    }
}

/// The records of the store at `root`, in the order they were written.
pub fn records_in(root: &Path) -> Vec<Value> {
    let epoch = OffsetDateTime::UNIX_EPOCH;
    let ever = epoch + time::Duration::days(365 * 200);
    onevcs_usage::read(root, epoch, ever)
        .map(|record| serde_json::to_value(record.expect("a record")).expect("JSON"))
        .collect()
}

#[cfg(unix)]
/// This test binary, as whoever it starts names it.
pub fn this_program() -> String {
    let path = std::env::current_exe().expect("this program's path");
    path.file_name()
        .expect("a name")
        .to_string_lossy()
        .into_owned()
}

/// What `command` wrote and how it ended.
pub fn run(command: &mut Command) -> Output {
    command.output().expect("the command runs")
}

pub fn text(bytes: &[u8]) -> String {
    String::from_utf8(bytes.to_vec()).expect("UTF-8")
}
