//! The substituted `gh` of the usage journeys: it answers each call with what a journey laid
//! down for it, its debug output the lines a real `gh` printed, and sends nothing.
//!
//! Compiled by `rustc` at journey time (`tests/e2e/usage/desk.rs`), never by cargo, and `std`
//! only for that reason. It finds its answers beside itself: in `<directory>/bin/gh`, they are
//! under `<directory>`.
//!
//! | File | What it is |
//! | --- | --- |
//! | `calls` | every invocation's arguments, one line each, written here |
//! | `requests` | every request made, as `METHOD path`, written here |
//! | `token` | what `gh auth token` prints where neither variable gives one |
//! | `answers/<n>/match` | text some argument of a call holds for this to be its answer |
//! | `answers/<n>/debug` | its debug output, as `GH_DEBUG=api` shows it, a NUL wherever one write ends and the next begins |
//! | `answers/<n>/{stdout,said,status}` | what it prints, says on standard error and exits with |
//! | `answers/<n>/reads` | what its standard input has to hold, read to its end first |
//! | `answers/<n>/asks` | a prompt, whose answer is read before anything is sent |
//! | `answers/<n>/leaves` | it leaves a process behind that holds its standard error |
//! | `answers/<n>/runs` | it runs itself by this path afterwards, as an extension of it would |

// llmlint: ignore-file[e2e_not_mocked] this is the substituted program itself, and
// `tests/e2e/usage/desk.rs` says why one stands in for `gh`.

use std::io::{BufRead, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{exit, Command, Stdio};

fn main() {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    if arguments == ["--linger"] {
        std::thread::sleep(std::time::Duration::from_secs(30));
        return;
    }
    let me = std::env::current_exe().expect("this program's path");
    let directory = me
        .parent()
        .and_then(Path::parent)
        .expect("<directory>/bin/gh")
        .to_owned();
    append(&directory.join("calls"), &arguments.join(" "));
    if arguments
        .iter()
        .take(2)
        .map(String::as_str)
        .eq(["auth", "token"])
    {
        let set = |name| {
            std::env::var(name)
                .ok()
                .filter(|value: &String| !value.is_empty())
        };
        match set("GH_TOKEN")
            .or_else(|| set("GITHUB_TOKEN"))
            .or_else(|| held(&directory))
        {
            Some(token) => println!("{token}"),
            None => {
                eprintln!("no oauth token found for github.com");
                exit(1);
            }
        }
        return;
    }
    let Some(answer) = answer_to(&directory, &arguments) else {
        eprintln!("stand-in: nothing was laid down for {arguments:?}");
        exit(98);
    };
    let read = |name: &str| std::fs::read(answer.join(name)).ok();

    if let Some(expected) = read("reads") {
        let mut given = Vec::new();
        std::io::stdin()
            .read_to_end(&mut given)
            .expect("standard input");
        if given != expected {
            eprintln!(
                "stand-in: standard input held {} bytes that are not the ones sent",
                given.len()
            );
            exit(97);
        }
    }
    if let Some(prompt) = read("asks") {
        say(&prompt);
        let mut answered = String::new();
        std::io::stdin()
            .lock()
            .read_line(&mut answered)
            .expect("an answer");
        if answered.trim().is_empty() {
            exit(96);
        }
    }
    if let Some(debug) = read("debug") {
        let debug = String::from_utf8(debug).expect("debug output is UTF-8");
        for line in debug.split_inclusive('\n') {
            if let Some(request) = request(line) {
                append(&directory.join("requests"), &request);
            }
            if shown(line) {
                for (number, written) in line.split('\0').enumerate() {
                    if number > 0 {
                        // Long enough that whoever reads this has read what came before.
                        std::thread::sleep(std::time::Duration::from_millis(50));
                    }
                    say(written.as_bytes());
                }
            }
        }
    }
    let mut stdout = std::io::stdout();
    stdout
        .write_all(&read("stdout").unwrap_or_default())
        .expect("standard output");
    stdout.flush().expect("standard output");
    say(&read("said").unwrap_or_default());
    if let Some(arguments) = read("runs") {
        let arguments = String::from_utf8(arguments).expect("arguments");
        let gh = std::env::var("STAND_IN_EXTENSION_RUNS").expect("the gh an extension finds");
        let ran = Command::new(gh)
            .args(arguments.split(' '))
            .output()
            .expect("the inner gh");
        // What the extension was told of it, which no debug output belongs in.
        std::fs::write(directory.join("told"), [ran.stdout, ran.stderr].concat()).expect("told");
    }
    if read("leaves").is_some() {
        let left = Command::new(&me)
            .arg("--linger")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .spawn()
            .expect("a process left behind");
        std::fs::write(directory.join("left"), left.id().to_string()).expect("its pid");
    }
    let status = read("status").and_then(|text| String::from_utf8(text).ok());
    exit(
        status
            .and_then(|text| text.trim().parse().ok())
            .unwrap_or(0),
    );
}

fn held(directory: &Path) -> Option<String> {
    let token = std::fs::read_to_string(directory.join("token")).ok()?;
    Some(token.trim().to_owned())
}

/// The first answer laid down for a call whose arguments hold its text.
fn answer_to(directory: &Path, arguments: &[String]) -> Option<PathBuf> {
    let mut answers: Vec<PathBuf> = std::fs::read_dir(directory.join("answers"))
        .ok()?
        .filter_map(|entry| Some(entry.ok()?.path()))
        .collect();
    answers.sort();
    let asked = arguments.join(" ");
    answers.into_iter().find(|answer| {
        let wanted = std::fs::read_to_string(answer.join("match")).unwrap_or_default();
        asked.contains(&wanted)
    })
}

/// The request a line of debug output shows being sent, as `METHOD path`.
fn request(line: &str) -> Option<String> {
    let mut words = line.strip_prefix("> ")?.split(' ');
    let (method, path) = (words.next()?, words.next()?);
    (path.starts_with('/') && !method.contains(':')).then(|| format!("{method} {path}"))
}

/// Whether `gh` shows a line of its debug output under this process's settings: all of it for
/// `api`, the request times and the commands it runs for any other, and none for neither.
/// `calls.rs` compares this with what `onevcs` passes on under each setting, so the two cannot
/// part unseen.
fn shown(line: &str) -> bool {
    let older = std::env::var("DEBUG").unwrap_or_default();
    let older = ["1", "true", "yes", "api"]
        .contains(&older.as_str())
        .then_some(older);
    let set = match std::env::var("GH_DEBUG") {
        Ok(set) if ["", "0", "false", "no"].contains(&set.as_str()) => None,
        Ok(set) => Some(set),
        Err(_) => older,
    };
    set.is_some_and(|set| {
        set.contains("api") || line.starts_with("* ") || line.starts_with("[git ")
    })
}

fn say(bytes: &[u8]) {
    let mut stderr = std::io::stderr();
    stderr
        .write_all(bytes)
        .and_then(|()| stderr.flush())
        .expect("standard error");
}

fn append(path: &Path, line: &str) {
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .expect("a log beside this program");
    file.write_all(format!("{line}\n").as_bytes())
        .expect("a line of it");
}
