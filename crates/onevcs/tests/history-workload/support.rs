//! A generated history, the release programs that read it, and what one of them opened.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::time::Duration;

use onevcs::testing;
use onevcs::EventKind;
use onevcs_testing::history::{self, History, HistoryShape};
use serde_json::{json, Map, Value};

/// Where the release programs were built, which the recipe that builds them says.
pub fn release(program: &str) -> PathBuf {
    let built = std::env::var_os("ONEVCS_HISTORY_WORKLOAD_BUILD")
        .expect("ONEVCS_HISTORY_WORKLOAD_BUILD: run `just _history-workload-test`");
    PathBuf::from(built).join(program)
}

/// Long enough that no later write can share a file's times, as onevcs counts it.
pub fn settle() {
    std::thread::sleep(Duration::from_millis(2_100));
}

pub struct Host {
    _dir: tempfile::TempDir,
    pub root: PathBuf,
    pub history: History,
    pub github: GitHub,
}

impl Host {
    pub fn of(shape: &HistoryShape) -> Self {
        let dir = scratch();
        let root = std::fs::canonicalize(dir.path()).expect("a scratch directory");
        let history = history::write(&root.join("history"), shape).expect("a history");
        Host {
            github: GitHub::answering(&root),
            _dir: dir,
            root,
            history,
        }
    }

    /// The small history the journeys read: three repositories, two of them with work in
    /// hand, and more streams than one process keeps to itself.
    pub fn small() -> Self {
        Self::of(&HistoryShape {
            repositories: 3,
            sessions: 90,
            bytes_per_session: 4_000,
            undecided_branches: 12,
            seed: 20_261_231,
        })
    }

    pub fn home(&self) -> &Path {
        &self.history.home
    }

    /// `program` over `home`, with nothing of the caller's environment but where programs are.
    pub fn program(&self, program: &Path, home: &Path) -> Command {
        let mut command = Command::new(program);
        command
            .current_dir(&self.root)
            .env_clear()
            .env("PATH", std::env::var_os("PATH").unwrap_or_default())
            .env("HOME", &self.root)
            .env("ONEVCS_HOME", home)
            .env("ONEVCS_USAGE_DISABLE", "1");
        self.github.answers(&mut command);
        command
    }

    pub fn onevcs(&self, home: &Path, args: &[&str]) -> Command {
        let mut command = self.program(&release("onevcs"), home);
        command.args(args);
        command
    }

    /// The program that asks `questions` of `home` in one process.
    pub fn asks(&self, home: &Path, questions: &Value) -> Command {
        let file = self.root.join(format!("questions-{}", unique()));
        std::fs::write(&file, questions.to_string()).expect("the questions");
        let mut command = self.program(&release("examples/history_asks"), home);
        command.arg(file);
        command
    }

    /// A copy of the state root as it stands, with every file onevcs keeps to read faster
    /// left out: what a host that has just lost them all would answer from.
    pub fn without_its_caches(&self) -> PathBuf {
        let copy = self.root.join(format!("bare-{}", unique()));
        copied(self.home(), &copy);
        for kept in ["cache", "decisions", "verdicts"] {
            let _ = std::fs::remove_dir_all(copy.join(kept));
        }
        copy
    }

    /// What `onevcs args --json` answers over `home`, in this history's own paths.
    pub fn json(&self, home: &Path, args: &[&str]) -> Value {
        let said = said(self.onevcs(home, args).arg("--json"));
        let said = said.replace(
            &*home.to_string_lossy(),
            &self.history.home.to_string_lossy(),
        );
        serde_json::from_str(&said).expect("a JSON answer")
    }

    pub fn stream(&self, token: &str) -> PathBuf {
        self.home().join("streams").join(format!("{token}.ndjson"))
    }

    /// Append events to `token`'s stream from another process, as another `onevcs` does.
    pub fn records(&self, token: &str, identity: &str, events: &[(EventKind, Value)]) {
        let written = self.lines(token, identity, events);
        self.appends(token, &written);
    }

    /// Append `text` to `token`'s stream from another process.
    pub fn appends(&self, token: &str, text: &str) {
        let addition = self.root.join(format!("addition-{}", unique()));
        std::fs::write(&addition, text).expect("what is appended");
        let appended = Command::new("sh")
            .args(["-c", "cat \"$0\" >> \"$1\""])
            .arg(&addition)
            .arg(self.stream(token))
            .status()
            .expect("sh");
        assert!(appended.success());
    }

    /// The lines onevcs's own writer leaves for `events`, continuing what the stream holds.
    pub fn lines(&self, token: &str, identity: &str, events: &[(EventKind, Value)]) -> String {
        let aside = self.root.join(format!("aside-{}", unique()));
        let stream = aside.join("streams").join(format!("{token}.ndjson"));
        std::fs::create_dir_all(stream.parent().expect("a parent")).expect("a directory");
        let before = match std::fs::copy(self.stream(token), &stream) {
            Ok(_) => std::fs::read_to_string(&stream).expect("the stream").len(),
            Err(_) => 0,
        };
        let events: Vec<(EventKind, Map<String, Value>)> = events
            .iter()
            .map(|(kind, payload)| (*kind, payload.as_object().expect("an object").clone()))
            .collect();
        testing::write_events(&aside, token, identity, &events).expect("the events");
        std::fs::read_to_string(&stream).expect("the stream")[before..].to_owned()
    }

    /// Put `text` in the place of `token`'s stream, in a file of the same size carrying the
    /// same modification time — which only what else the filesystem says can tell apart.
    pub fn replaces(&self, token: &str, text: &str) {
        let path = self.stream(token);
        let was = std::fs::metadata(&path).expect("the stream");
        assert_eq!(text.len() as u64, was.len(), "the premise: the same size");
        let staged = path.with_extension("staged");
        std::fs::write(&staged, text).expect("the replacement");
        std::fs::File::options()
            .write(true)
            .open(&staged)
            .and_then(|file| file.set_modified(was.modified()?))
            .expect("the same time");
        std::fs::rename(&staged, &path).expect("the replacement in place");
        let now = std::fs::metadata(&path).expect("the stream");
        assert_eq!(now.modified().ok(), was.modified().ok(), "the premise");
    }

    /// A whole stream saying `events` in exactly as many bytes as `token`'s holds now.
    pub fn same_size(&self, token: &str, identity: &str, events: &[(EventKind, Value)]) -> String {
        let size = std::fs::metadata(self.stream(token))
            .expect("the stream")
            .len() as usize;
        let blank = format!("{token}-blank");
        // Padding in several events, each well inside what one payload may hold.
        let mut padding = vec![1];
        loop {
            let mut padded: Vec<(EventKind, Value)> = padding
                .iter()
                .map(|length| json!({"padding": "x".repeat(*length)}))
                .map(|payload| (EventKind::SessionOpened, payload))
                .collect();
            padded.extend(events.iter().cloned());
            let text = self.lines(&blank, identity, &padded).replace(&blank, token);
            let missing = size
                .checked_sub(text.len())
                .expect("the premise: a stream with room for the events");
            match missing {
                0 => return text,
                1..=2_000 => *padding.last_mut().expect("some") += missing,
                _ => padding.push(1_000),
            }
        }
    }

    /// Squash `branch` onto its repository's base, there and on its origin, and answer the
    /// commit it landed as. Nothing of onevcs's records it, and the commit does not say what
    /// it landed, so until a stream does no read may call the branch landed.
    pub fn squashes(&self, repository: &str, branch: &str) -> String {
        let checkout = self.checkout(repository);
        let git = |args: &[&str]| self.git(&checkout, args);
        git(&["merge", "-q", "--squash", branch]);
        git(&[
            "commit",
            "-q",
            "--allow-empty",
            "-m",
            "chore: work of somebody's",
        ]);
        git(&["push", "-q", "origin", "main"]);
        git(&["rev-parse", "main"])
    }

    pub fn checkout(&self, repository: &str) -> PathBuf {
        let alias = repository.rsplit('/').next().expect("a repository's name");
        self.root.join("history/checkouts").join(alias)
    }

    /// Git in `repo`, its synthetic addresses routed as the history says to route them.
    pub fn git(&self, repo: &Path, args: &[&str]) -> String {
        let ran = Command::new("git")
            .current_dir(repo)
            .args(args)
            .env_clear()
            .env("PATH", std::env::var_os("PATH").unwrap_or_default())
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", &self.history.git_config)
            .envs(["AUTHOR", "COMMITTER"].into_iter().flat_map(|who| {
                [
                    (format!("GIT_{who}_NAME"), "Fixture"),
                    (format!("GIT_{who}_EMAIL"), "fixture@example.invalid"),
                ]
            }))
            .output()
            .expect("git");
        assert!(
            ran.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&ran.stderr)
        );
        String::from_utf8_lossy(&ran.stdout).trim().to_owned()
    }

    /// The tokens of the repository's undecided sessions, by branch, in order.
    pub fn undecided(&self, repository: &str) -> Vec<&history::HistoryBranch> {
        self.history
            .undecided
            .iter()
            .filter(|branch| branch.repository == repository)
            .collect()
    }
}

fn scratch() -> tempfile::TempDir {
    let under = std::env::var_os("ONEPIPELINE_NODE_SCRATCH_DIR")
        .map_or_else(std::env::temp_dir, PathBuf::from);
    tempfile::tempdir_in(under).expect("a scratch directory")
}

fn unique() -> usize {
    use std::sync::atomic::{AtomicUsize, Ordering};
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

pub fn copied(from: &Path, to: &Path) {
    // `-p`, because a stream's times are part of what these journeys are about.
    let copied = Command::new("cp")
        .args(["-Rp"])
        .arg(from)
        .arg(to)
        .status()
        .expect("cp");
    assert!(copied.success(), "{} copied", from.display());
}

/// What `command` printed, having succeeded.
pub fn said(command: &mut Command) -> String {
    let Output {
        status,
        stdout,
        stderr,
    } = command.output().expect("the program runs");
    assert!(
        status.success(),
        "{command:?}: {}",
        String::from_utf8_lossy(&stderr)
    );
    String::from_utf8(stdout).expect("text")
}

/// What one process and all it started read, opened and ran.
#[derive(Debug, Default)]
pub struct Traced {
    pub bytes: u64,
    pub opens: BTreeMap<String, usize>,
    /// How many files and links under `/proc` were read, its own listing among them.
    pub proc_reads: usize,
    /// What each git process was started as.
    pub git: Vec<String>,
    pub said: String,
}

impl Traced {
    /// How often each stream of `home` was opened, by its token.
    pub fn streams(&self, home: &Path) -> BTreeMap<String, usize> {
        let streams = format!("{}/", home.join("streams").display());
        self.opens
            .iter()
            .filter_map(|(path, times)| {
                let token = path.strip_prefix(&streams)?.strip_suffix(".ndjson")?;
                Some((token.to_owned(), *times))
            })
            .collect()
    }

    pub fn opened(&self) -> usize {
        self.opens.values().sum()
    }
}

/// `command`, run under `strace`.
pub fn traced(command: &Command) -> Traced {
    let trace = tempfile::NamedTempFile::new().expect("a trace");
    let mut tracing = Command::new("strace");
    tracing
        .args(["-f", "-qq", "-s", "4096", "-e"])
        .arg("trace=read,pread64,readv,preadv,open,openat,openat2,readlink,readlinkat,execve")
        .arg("-o")
        .arg(trace.path())
        .arg(command.get_program())
        .args(command.get_args())
        .env_clear()
        .envs(
            command
                .get_envs()
                .filter_map(|(key, value)| Some((key, value?))),
        );
    if let Some(directory) = command.get_current_dir() {
        tracing.current_dir(directory);
    }
    let said = said(&mut tracing);
    let mut traced = Traced {
        said,
        ..Traced::default()
    };
    // A call another thread's interrupts is printed in two parts, and only the first names
    // the file; each thread has at most one such call open.
    let mut unfinished: BTreeMap<&str, &str> = BTreeMap::new();
    let text =
        String::from_utf8_lossy(&std::fs::read(trace.path()).expect("the trace")).into_owned();
    for line in text.lines() {
        let Some((thread, call)) = line.split_once(' ') else {
            continue;
        };
        let call = call.trim_start();
        if call.ends_with("<unfinished ...>") {
            unfinished.insert(thread, call);
            continue;
        }
        let begun = match call.starts_with("<... ") {
            true => unfinished.remove(thread).unwrap_or_default(),
            false => call,
        };
        let quoted = || begun.split('"').nth(1).unwrap_or_default();
        // Counted whether or not it was answered: another user's process is asked about too.
        if Path::new(quoted()).starts_with("/proc") && !begun.starts_with("execve") {
            traced.proc_reads += 1;
        }
        let answered = call
            .rsplit_once(" = ")
            .and_then(|(_, answer)| answer.split(' ').next()?.parse::<u64>().ok());
        let Some(answered) = answered else {
            continue;
        };
        match begun.split('(').next().unwrap_or_default() {
            "read" | "pread64" | "readv" | "preadv" => traced.bytes += answered,
            "open" | "openat" | "openat2" => {
                *traced.opens.entry(quoted().to_owned()).or_default() += 1;
            }
            "execve" if quoted().ends_with("/git") => traced.git.push(begun.to_owned()),
            _ => {}
        }
    }
    traced
}

/// The stand-in for GitHub, and what it has been asked.
pub struct GitHub {
    here: PathBuf,
}

impl GitHub {
    fn answering(root: &Path) -> Self {
        let here = root.join("github");
        std::fs::create_dir(&here).expect("a directory");
        let built = Command::new("rustc")
            .args(["--edition", "2021", "-O", "-o"])
            .arg(here.join("gh"))
            .arg(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/history-workload/gh.rs"))
            .output()
            .expect("rustc, of the toolchain this suite runs under");
        assert!(
            built.status.success(),
            "{}",
            String::from_utf8_lossy(&built.stderr)
        );
        GitHub { here }
    }

    pub fn answers(&self, command: &mut Command) {
        command
            .env("ONEVCS_GH", self.here.join("gh"))
            .env("HISTORY_GITHUB", &self.here);
    }

    pub fn takes(&self, milliseconds: u64) {
        std::fs::write(self.here.join("delay"), milliseconds.to_string()).expect("the delay");
    }

    /// Whether GraphQL is refused to this credential, which leaves the REST reads.
    pub fn refuses_graphql(&self, refused: bool) {
        let marked = self.here.join("refuse-graphql");
        match refused {
            true => std::fs::write(marked, "").expect("the refusal"),
            false => std::fs::remove_file(marked).expect("the refusal withdrawn"),
        }
    }

    /// Where the answer to the request `name` is kept.
    fn answer_to(&self, name: &str) -> PathBuf {
        let named = name
            .chars()
            .map(|letter| match letter.is_ascii_alphanumeric() {
                true => letter,
                false => '_',
            });
        self.here.join(named.collect::<String>())
    }

    /// Answer the request `name` is for with `body`.
    pub fn says(&self, name: &str, body: &Value) {
        std::fs::write(self.answer_to(name), body.to_string()).expect("an answer");
    }

    /// Change the one value at `pointer` of what is answered to `name`, and hand back what
    /// it was.
    pub fn amends(&self, name: &str, pointer: &str, value: Value) -> Value {
        let text = std::fs::read(self.answer_to(name)).expect("an answer");
        let mut body: Value = serde_json::from_slice(&text).expect("JSON");
        let at = body.pointer_mut(pointer).expect("a value there");
        let was = std::mem::replace(at, value);
        self.says(name, &body);
        was
    }

    /// Every request since this was last asked.
    pub fn asked(&self) -> Vec<String> {
        let noted = self.here.join("asked");
        let asked = std::fs::read_to_string(&noted).unwrap_or_default();
        let _ = std::fs::remove_file(noted);
        asked.lines().map(str::to_owned).collect()
    }
}
