//! Recording: each GitHub request a `gh` makes is one record in the usage store, and whoever
//! asked `gh` for something is told exactly what it would have told them unrecorded.
//!
//! Each journey drives the built `onevcs`, as a verb that calls GitHub or behind the installed
//! shim, over a `gh` that prints the debug output real `gh` printed. What GitHub was sent is
//! read off that program's own log, never off the records alone.

// llmlint: ignore-file[e2e_not_mocked] `desk.rs` says in full what the one substituted program
// is and why; everything else these journeys run is real.

use std::process::Stdio;

use serde_json::{json, Value};
#[cfg(unix)]
mod calls;
pub mod desk;
#[cfg(unix)]
mod header_forms;
#[cfg(unix)]
mod operations;
#[cfg(unix)]
mod unix;

use desk::{run, text, Answer, Desk};

#[test]
fn the_shim_stands_before_the_real_gh_and_leaves_as_it_came() {
    let desk = Desk::new();
    desk.gh.answers(
        "",
        &desk
            .captured("rate-limit")
            .with("stdout", "from the real gh\n"),
    );
    // Whatever a shell finds under the name `gh`, which on Windows is `gh.cmd`.
    let found = || {
        let mut shell = if cfg!(windows) {
            let mut shell = desk.command("cmd");
            shell.args(["/d", "/c", "gh api rate_limit"]);
            shell
        } else {
            let mut shell = desk.command("sh");
            shell.args(["-c", "gh api rate_limit"]);
            shell
        };
        let output = run(shell.stdin(Stdio::null()));
        assert_eq!(text(&output.stdout), "from the real gh\n", "{output:?}");
        assert!(output.status.success());
        desk.records().len()
    };
    let shim = |verb: &str| {
        run(desk
            .onevcs()
            .args(["usage", "shim", verb, "--dir"])
            .arg(desk.shims()))
    };
    let written = || {
        let mut names: Vec<String> = std::fs::read_dir(desk.shims())
            .expect("the shim's directory")
            .map(|entry| {
                entry
                    .expect("an entry")
                    .file_name()
                    .into_string()
                    .expect("a name")
            })
            .collect();
        names.sort();
        names
    };
    // What a verb prints of the files it wrote or deleted.
    let listed = |files: &[&str]| -> String {
        files
            .iter()
            .map(|name| format!("{}\n", desk.shims().join(name).display()))
            .collect()
    };
    let files: &[&str] = if cfg!(windows) {
        &["gh", "gh.cmd"]
    } else {
        &["gh"]
    };
    assert_eq!(found(), 0);
    assert!(
        !desk.path("tools").exists(),
        "install makes it, and what it is in"
    );

    // Twice, as an upgrade of onevcs is followed by: the second replaces its own.
    for _ in 0..2 {
        let installed = shim("install");
        assert!(installed.status.success(), "{installed:?}");
        assert_eq!(text(&installed.stdout), listed(files));
        assert_eq!(written(), files);
    }
    assert_eq!(found(), 1, "one record for one call");

    let removed = shim("remove");
    assert!(removed.status.success(), "{removed:?}");
    assert_eq!(text(&removed.stdout), listed(files));
    assert_eq!(written(), [""; 0]);
    assert_eq!(found(), 1, "and none once it is gone");
    let nothing_left = shim("remove");
    assert!(nothing_left.status.success(), "{nothing_left:?}");
    assert_eq!(text(&nothing_left.stdout), "");

    // Where only one of the two is somebody else's, the other goes and theirs stays.
    if cfg!(windows) {
        assert!(shim("install").status.success());
        std::fs::write(desk.shims().join("gh"), "theirs").expect("somebody's gh");
        let removed = shim("remove");
        assert!(removed.status.success(), "{removed:?}");
        assert_eq!(text(&removed.stdout), listed(&["gh.cmd"]));
        assert_eq!(written(), ["gh"]);
    }

    // One somebody else wrote is neither replaced nor deleted, and nothing is left beside it.
    let theirs = desk.shims().join("gh");
    std::fs::write(&theirs, "#!/bin/sh\nexit 3\n").expect("somebody's gh");
    for verb in ["install", "remove"] {
        let refused = shim(verb);
        assert_eq!(refused.status.code(), Some(2), "{refused:?}");
        let said = text(&refused.stderr);
        assert!(said.contains(&theirs.display().to_string()), "{said}");
        assert!(said.contains("did not write"), "{said}");
        assert_eq!(written(), ["gh"]);
        let kept = std::fs::read_to_string(&theirs).expect("somebody's gh");
        assert_eq!(kept, "#!/bin/sh\nexit 3\n");
    }
}

#[test]
fn a_shim_runs_an_onevcs_whose_path_holds_what_its_script_would_read() {
    let desk = Desk::new();
    desk.gh
        .answers("", &desk.captured("not-found").with("stdout", "through\n"));
    // A link beside the binary itself: no copy of it, and no other filesystem to link across.
    // Unescaped, the one quote would end the shell's, and `%PATH%` be what the batch file's
    // interpreter puts there.
    let built = assert_cmd::cargo::cargo_bin("onevcs");
    let name = format!(
        "onevcs-{}-it's %PATH%{}",
        std::process::id(),
        std::env::consts::EXE_SUFFIX
    );
    let linked = built.with_file_name(name);
    std::fs::hard_link(&built, &linked).expect("another name for the binary");
    let installed = desk
        .command(&linked)
        .args(["usage", "shim", "install", "--dir"])
        .arg(desk.shims())
        .output();
    let called = desk.shim(&["api", "it"]).output();
    std::fs::remove_file(&linked).expect("the name is taken back");
    let installed = installed.expect("it runs");
    assert!(installed.status.success(), "{installed:?}");
    let called = called.expect("the shim runs");
    assert_eq!(text(&called.stdout), "through\n", "{called:?}");
    assert!(called.status.success(), "{called:?}");
    assert_eq!(desk.records().len(), 1);
}

/// A shim left behind by an `onevcs` that has since been removed — a temporary build, an
/// uninstalled release — runs the real `gh` as it is and records nothing, rather than breaking
/// every `gh` on the host until somebody finds it.
#[test]
fn a_shim_whose_onevcs_is_gone_runs_the_real_gh_and_records_nothing() {
    use std::io::Write as _;
    use std::path::{Path, PathBuf};

    let desk = Desk::new();
    let answer = desk
        .captured("rest-query")
        .with("reads", "piped in\n")
        .with("stdout", "merged\n")
        .with("said", "gh: it is not mergeable\n")
        .with("status", "4");
    desk.gh.answers("--input -", &answer);
    // A second name for the binary, which this journey can take away without taking the build.
    let built = assert_cmd::cargo::cargo_bin("onevcs");
    let doomed = built.with_file_name(format!(
        "onevcs-{}-doomed{}",
        std::process::id(),
        std::env::consts::EXE_SUFFIX
    ));
    std::fs::hard_link(&built, &doomed).expect("another name for the binary");
    // A second shim of the same onevcs, before the real gh: stale too, and passed over.
    let stale = desk.path("stale");
    for directory in [desk.shims(), stale.clone()] {
        let installed = run(desk
            .command(&doomed)
            .args(["usage", "shim", "install", "--dir"])
            .arg(directory));
        assert!(installed.status.success(), "{installed:?}");
    }
    // Before the real gh too: a directory by gh's name, which no shell can run.
    let named_gh = if cfg!(windows) { "gh.exe" } else { "gh" };
    let not_a_file = desk.path("not-a-file");
    std::fs::create_dir_all(not_a_file.join(named_gh)).expect("a directory named gh");
    let path = |directories: &[PathBuf]| std::env::join_paths(directories).expect("a PATH");
    let fed = |mut command: std::process::Command| {
        let mut running = command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("the shim");
        let mut stdin = running.stdin.take().expect("its standard input");
        // A shim that never runs gh never reads it.
        let _ = stdin.write_all(b"piped in\n");
        drop(stdin);
        running.wait_with_output().expect("it ends")
    };
    let naming = |path: &std::ffi::OsStr, real: Option<&Path>| {
        let mut command = desk.shim(&["api", "repos/acme/alpha/merges", "--input", "-"]);
        command.env("PATH", path);
        if let Some(real) = real {
            command.env("ONEVCS_USAGE_REAL_GH", real);
        }
        command
    };
    let through_naming = |path: &std::ffi::OsStr, real: Option<&Path>| fed(naming(path, real));
    let through = |path: &std::ffi::OsStr| through_naming(path, None);
    let asked = "api repos/acme/alpha/merges --input -";
    #[cfg(not(unix))]
    let before_the_real_gh = vec![desk.shims(), stale.clone(), not_a_file];
    #[cfg(unix)]
    let before_the_real_gh = {
        let mut before_the_real_gh = vec![desk.shims(), stale.clone(), not_a_file];
        use std::os::unix::fs::PermissionsExt as _;
        // A gh that carries the mark below a line of its own is a shim all the same, as
        // `onevcs usage shim remove` reads one, and is passed over rather than run.
        let mark = std::fs::read_to_string(desk.shims().join("gh"))
            .expect("the shim")
            .lines()
            .find(|line| line.contains("onevcs usage shim"))
            .expect("its mark")
            .to_owned();
        let relabelled = desk.path("relabelled");
        std::fs::create_dir(&relabelled).expect("a directory");
        std::fs::write(
            relabelled.join("gh"),
            format!("#!/bin/sh\n# a line somebody added first\n{mark}\necho ran >&2\nexit 9\n"),
        )
        .expect("a marked gh");
        std::fs::set_permissions(
            relabelled.join("gh"),
            std::fs::Permissions::from_mode(0o755),
        )
        .expect("executable");
        before_the_real_gh.push(relabelled);
        // So is one whose mark is its last line, with no newline after it.
        let unterminated = desk.path("unterminated");
        std::fs::create_dir(&unterminated).expect("a directory");
        std::fs::write(
            unterminated.join("gh"),
            format!("#!/bin/sh\necho ran >&2\nexit 9\n# {mark}"),
        )
        .expect("a marked gh");
        std::fs::set_permissions(
            unterminated.join("gh"),
            std::fs::Permissions::from_mode(0o755),
        )
        .expect("executable");
        before_the_real_gh.push(unterminated);
        let not_runnable = desk.path("not-runnable");
        std::fs::create_dir(&not_runnable).expect("a directory");
        std::fs::write(not_runnable.join("gh"), "#!/bin/sh\nexit 9\n").expect("a gh");
        std::fs::set_permissions(
            not_runnable.join("gh"),
            std::fs::Permissions::from_mode(0o644),
        )
        .expect("not executable");
        before_the_real_gh.push(not_runnable);
        before_the_real_gh
    };
    let to_the_real_gh = path(&[before_the_real_gh, vec![desk.gh.bin()]].concat());
    // Whatever runs, the real gh was told exactly what the shim was, once, and said the same.
    let passes_running = |command: std::process::Command| {
        let calls_before = desk.gh.calls().len();
        let passed = fed(command);
        assert_eq!(text(&passed.stdout), "merged\n", "{passed:?}");
        assert_eq!(text(&passed.stderr), "gh: it is not mergeable\n");
        assert_eq!(passed.status.code(), Some(4));
        assert_eq!(
            desk.gh.calls()[calls_before..],
            [asked],
            "the real gh ran once, with the arguments given"
        );
        assert_eq!(desk.records(), [Value::Null; 0], "and nothing was recorded");
    };
    let passes = |path: &std::ffi::OsStr, real: Option<&Path>| passes_running(naming(path, real));

    // While its onevcs is there, the shim records through it.
    let recorded = through(&to_the_real_gh);
    let gone = std::fs::remove_file(&doomed);
    assert_eq!(text(&recorded.stdout), "merged\n", "{recorded:?}");
    assert_eq!(text(&recorded.stderr), "gh: it is not mergeable\n");
    assert_eq!(recorded.status.code(), Some(4));
    assert_eq!(desk.records().len(), 1, "recorded as before");
    desk.forgets();
    gone.expect("the onevcs the shim names is removed");

    // Once it is gone, the real gh is told the same, says the same, and exits the same.
    passes(&to_the_real_gh, None);

    // One that can be run and not read may be a shim, and is passed over.
    #[cfg(unix)]
    let unreadable = {
        use std::os::unix::fs::PermissionsExt as _;
        let directory = desk.path("unreadable");
        let gh = directory.join("gh");
        std::fs::create_dir(&directory).expect("a directory");
        std::fs::write(&gh, "#!/bin/sh\necho ran >&2\nexit 9\n").expect("a gh");
        std::fs::set_permissions(&gh, std::fs::Permissions::from_mode(0o111)).expect("unreadable");
        passes(&path(&[desk.shims(), directory, desk.gh.bin()]), None);
        gh
    };

    // A gh short enough to be read for the mark, and without it, is run: found on PATH, or named
    // where PATH holds none.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        let wrapper = desk.path("wrapper");
        let gh = wrapper.join("gh");
        std::fs::create_dir(&wrapper).expect("a directory");
        let forwards = format!("#!/bin/sh\nexec '{}' \"$@\"\n", desk.gh.program().display());
        std::fs::write(&gh, forwards).expect("a gh");
        std::fs::set_permissions(&gh, std::fs::Permissions::from_mode(0o755)).expect("executable");
        passes(&path(&[desk.shims(), wrapper]), None);
        passes(&path(&[desk.shims()]), Some(&gh));
    }

    // One that is a batch file is found as the recorder finds one: `gh.cmd` before `gh.bat` in
    // one directory, and either passes what it was given, and its exit status, through.
    #[cfg(windows)]
    {
        let forwards = format!("@\"{}\" %*\r\n", desk.gh.program().display());
        let both = desk.path("both");
        std::fs::create_dir(&both).expect("a directory");
        std::fs::write(both.join("gh.cmd"), &forwards).expect("a gh.cmd");
        std::fs::write(both.join("gh.bat"), "@echo ran>&2\r\n@exit /b 9\r\n").expect("a gh.bat");
        passes(&path(&[desk.shims(), both.clone(), desk.gh.bin()]), None);
        passes(&path(&[desk.shims()]), Some(&both.join("gh.cmd")));
        let batch = desk.path("batch");
        std::fs::create_dir(&batch).expect("a directory");
        std::fs::write(batch.join("gh.bat"), &forwards).expect("a gh.bat");
        passes(&path(&[desk.shims(), batch.clone(), desk.gh.bin()]), None);
        passes(&path(&[desk.shims()]), Some(&batch.join("gh.bat")));

        // One whose mark cannot be looked for is never the gh: it is passed over on PATH, and
        // refused where it is named. Nothing can read a file held open unshared, and a Windows
        // with no `findstr` where `SystemRoot` says it is can read none.
        use std::os::windows::fs::OpenOptionsExt as _;
        let unread = desk.path("unread");
        std::fs::create_dir(&unread).expect("a directory");
        let unread_gh = unread.join("gh.cmd");
        std::fs::write(&unread_gh, "@echo ran>&2\r\n@exit /b 9\r\n").expect("a gh.cmd");
        let on_path = path(&[desk.shims(), unread, desk.gh.bin()]);
        let refuses = |command: std::process::Command| {
            let calls = desk.gh.calls().len();
            let refused = fed(command);
            assert_eq!(refused.status.code(), Some(127), "{refused:?}");
            let said = text(&refused.stderr);
            assert!(said.contains(&unread_gh.display().to_string()), "{said}");
            assert!(said.contains("not the GitHub CLI"), "{said}");
            assert_eq!(desk.gh.calls().len(), calls, "nor was PATH searched");
            assert_eq!(desk.records(), [Value::Null; 0]);
        };
        let held = std::fs::OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(&unread_gh)
            .expect("held open");
        passes(&on_path, None);
        refuses(naming(&on_path, Some(&unread_gh)));
        drop(held);
        for real in [None, Some(unread_gh.as_path())] {
            let mut without_findstr = naming(&on_path, real);
            without_findstr.env("SystemRoot", desk.path("no-windows"));
            match real {
                None => passes_running(without_findstr),
                Some(_) => refuses(without_findstr),
            }
        }
    }

    // A marked file is a shim up to the longest a shim is, byte for byte, with or without a last
    // newline; one byte past it, whatever it says, it is the gh that runs. `onevcs usage shim
    // remove` reads each the same way, so the script's recognizer and the binary's agree.
    let (name, comment, newline, body) = if cfg!(windows) {
        ("gh.cmd", "rem ", "\r\n", "@echo ran>&2\r\n@exit /b 9\r\n")
    } else {
        ("gh", "# ", "\n", "#!/bin/sh\necho ran >&2\nexit 9\n")
    };
    let mark = std::fs::read_to_string(desk.shims().join(name))
        .expect("the shim")
        .lines()
        .find(|line| line.contains("onevcs usage shim"))
        .expect("its mark")
        .to_owned();
    let longest = 16 * 1024;
    for (size, terminated) in [
        (longest, true),
        (longest, false),
        (longest + 1, true),
        (longest + 1, false),
    ] {
        let head = format!("{body}{mark}{newline}{comment}");
        let tail = if terminated { newline } else { "" };
        let padding = "x".repeat(size - head.len() - tail.len());
        let sized = desk.path(&format!("sized-{size}-{terminated}"));
        std::fs::create_dir(&sized).expect("a directory");
        std::fs::write(sized.join(name), format!("{head}{padding}{tail}")).expect("a marked gh");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            std::fs::set_permissions(sized.join(name), std::fs::Permissions::from_mode(0o755))
                .expect("executable");
        }
        assert_eq!(
            std::fs::metadata(sized.join(name)).expect("written").len(),
            size as u64
        );
        let through_it = path(&[desk.shims(), sized.clone(), desk.gh.bin()]);
        if size <= longest {
            passes(&through_it, None);
        } else {
            let calls = desk.gh.calls().len();
            let ran = through(&through_it);
            assert_eq!(
                text(&ran.stderr),
                format!("ran{newline}"),
                "{size} {terminated}: {ran:?}"
            );
            assert_eq!(ran.status.code(), Some(9));
            assert_eq!(
                desk.gh.calls().len(),
                calls,
                "the gh before the real one ran"
            );
            assert_eq!(desk.records(), [Value::Null; 0]);
        }
        let removed = run(desk
            .onevcs()
            .args(["usage", "shim", "remove", "--dir"])
            .arg(&sized));
        assert_eq!(
            removed.status.code(),
            Some(if size <= longest { 0 } else { 2 }),
            "{size} {terminated}: {removed:?}"
        );
    }

    // What is left where it was and cannot run is gone just the same: a directory, or a file
    // that is no program any more.
    std::fs::create_dir(&doomed).expect("a directory in its place");
    passes(&to_the_real_gh, None);
    std::fs::remove_dir(&doomed).expect("the directory is taken back");
    #[cfg(unix)]
    {
        std::fs::write(&doomed, "not a program any more").expect("a file in its place");
        passes(&to_the_real_gh, None);
        std::fs::remove_file(&doomed).expect("the file is taken back");
    }

    // With no gh but shims, it says what is missing rather than running itself.
    let calls = desk.gh.calls().len();
    for only_shims in [path(&[desk.shims()]), path(&[desk.shims(), stale.clone()])] {
        let refused = through(&only_shims);
        assert_eq!(refused.status.code(), Some(127), "{refused:?}");
        assert_eq!(text(&refused.stdout), "");
        let said = text(&refused.stderr);
        assert!(said.contains(&doomed.display().to_string()), "{said}");
        assert!(said.contains("is gone"), "{said}");
        assert!(said.contains("no other gh on PATH"), "{said}");
    }
    assert_eq!(desk.gh.calls().len(), calls, "the real gh was not run");

    // The real gh named for it is the one it runs, as it is for `onevcs gh`.
    let shims_only = path(&[desk.shims()]);
    passes(&shims_only, Some(&desk.gh.program()));
    // Windows reads either separator in it, and there the shim for Git's shell, which finds `gh`
    // rather than `gh.cmd`, takes both as well.
    #[cfg(windows)]
    {
        let forward = PathBuf::from(desk.gh.program().display().to_string().replace('\\', "/"));
        passes(&shims_only, Some(&forward));
        let inherited = std::env::var_os("PATH").expect("a PATH");
        let directories: Vec<PathBuf> = std::iter::once(desk.shims())
            .chain(std::env::split_paths(&inherited))
            .collect();
        for real in [desk.gh.program(), forward] {
            let mut shell = desk.command("bash");
            shell
                .args(["-c", &format!("gh {asked}")])
                .env("PATH", path(&directories))
                .env("ONEVCS_USAGE_REAL_GH", real);
            passes_running(shell);
        }
    }
    // And one that is not the GitHub CLI is refused, never searched past: a relative path,
    // though from where the shim runs it names the real gh, nothing, a directory, and a shim.
    let relative = desk
        .gh
        .program()
        .strip_prefix(desk.path(""))
        .expect("the real gh is on the desk")
        .to_path_buf();
    let shim = desk
        .shims()
        .join(if cfg!(windows) { "gh.cmd" } else { "gh" });
    // Outside Windows, one it cannot read; and a drive is no root there: `C:/gh` is the real gh
    // below where the shim runs.
    #[cfg(unix)]
    let refused_on_unix = {
        std::fs::create_dir(desk.path("C:")).expect("a directory named like a drive");
        std::os::unix::fs::symlink(desk.gh.program(), desk.path("C:").join("gh"))
            .expect("the real gh under it");
        [unreadable, PathBuf::from("C:/gh")]
    };
    #[cfg(not(unix))]
    let refused_on_unix: [PathBuf; 0] = [];
    let calls = desk.gh.calls().len();
    for override_ in [
        relative,
        desk.path("nothing-here"),
        desk.path("stale"),
        shim,
    ]
    .into_iter()
    .chain(refused_on_unix)
    {
        let refused = through_naming(&path(&[desk.shims(), desk.gh.bin()]), Some(&override_));
        assert_eq!(
            refused.status.code(),
            Some(127),
            "{override_:?}: {refused:?}"
        );
        let said = text(&refused.stderr);
        assert!(said.contains(&override_.display().to_string()), "{said}");
        assert!(said.contains("not the GitHub CLI"), "{said}");
    }
    assert_eq!(desk.gh.calls().len(), calls, "the real gh was not run");
    assert_eq!(desk.records(), [Value::Null; 0]);
}

#[test]
fn what_is_piped_to_the_shim_reaches_gh_whole_and_gh_s_answer_comes_back() {
    use std::io::Write as _;

    let desk = Desk::new();
    desk.installs_the_shim();
    // More than a pipe holds, with bytes that are no text.
    let piped: Vec<u8> = (0..300_000_u32).map(|at| (at % 251) as u8).collect();
    let answer = desk
        .captured("rest-query")
        .with("reads", piped.clone())
        .with("stdout", [b"merged\r\n".as_slice(), &[0xff, 0x00]].concat())
        .with("said", "gh: it is not mergeable\n")
        .with("status", "4");
    desk.gh.answers("--input -", &answer);
    let mut running = desk
        .shim(&["api", "repos/acme/alpha/merges", "--input", "-"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("the shim");
    let mut stdin = running.stdin.take().expect("its standard input");
    assert_eq!(
        desk.gh.requests(),
        [""; 0],
        "nothing is sent before its input ends"
    );
    stdin.write_all(&piped).expect("it is read");
    drop(stdin);
    let output = running.wait_with_output().expect("it ends");
    assert_eq!(text(&output.stderr), "gh: it is not mergeable\n");
    assert_eq!(
        output.stdout,
        [b"merged\r\n".as_slice(), &[0xff, 0x00]].concat()
    );
    assert_eq!(output.status.code(), Some(4));
    assert_eq!(desk.gh.requests().len(), 1);
    assert_eq!(desk.records().len(), 1);
}

#[test]
fn a_ci_job_s_requests_name_the_job_and_nobody_else_s_name_one() {
    let desk = Desk::new();
    desk.installs_the_shim();
    desk.gh.answers("", &desk.captured("rate-limit"));
    let job = [
        ("repository", "GITHUB_REPOSITORY", "acme/alpha"),
        ("workflow", "GITHUB_WORKFLOW", "CI"),
        ("job", "GITHUB_JOB", "gate"),
        ("run_id", "GITHUB_RUN_ID", "77"),
        ("run_attempt", "GITHUB_RUN_ATTEMPT", "2"),
        ("runner_os", "RUNNER_OS", "Linux"),
        ("instance", onevcs_usage::CI_INSTANCE_ENV, "c4242"),
    ];
    run(desk
        .shim(&["api", "rate_limit"])
        .env("GITHUB_ACTIONS", "true")
        .envs(job.iter().map(|(_, name, value)| (name, value))));
    run(&mut desk.shim(&["api", "rate_limit"]));
    let expected: serde_json::Map<String, Value> = job
        .iter()
        .map(|(key, _, value)| ((*key).to_owned(), (*value).into()))
        .collect();
    let records = desk.records();
    assert_eq!(records[0]["ci"], Value::Object(expected));
    assert_eq!(records[1]["ci"], Value::Null);
}

#[test]
fn a_request_names_the_session_it_was_made_from_and_the_labels_it_inherited() {
    let desk = Desk::new();
    desk.installs_the_shim();
    desk.gh.answers("", &desk.captured("rate-limit"));
    for name in [
        "CLAUDE_CODE_SESSION_ID",
        "CLAUDE_SESSION_ID",
        "CODEX_SESSION_ID",
    ] {
        let call = || {
            let mut call = desk.shim(&["api", "rate_limit"]);
            call.env(name, "session-of-the-harness");
            call
        };
        run(&mut call());
        run(call().env(onevcs_usage::MANAGER_SESSION_ENV, "the-manager-s"));
        let sessions: Vec<Value> = desk
            .records()
            .iter()
            .map(|r| r["manager_session"].clone())
            .collect();
        assert_eq!(
            sessions,
            ["session-of-the-harness", "the-manager-s"],
            "{name}"
        );
        desk.forgets();
    }
    let labels = json!({"onepipeline.run_id": "run-1", "onevcs.verb": "publish"});
    run(desk
        .shim(&["api", "rate_limit"])
        .env(onevcs_usage::LABELS_ENV, labels.to_string()));
    assert_eq!(desk.records()[0]["labels"], labels);
}

#[test]
fn a_gh_its_starter_already_captures_is_recorded_by_that_one_alone() {
    let desk = Desk::new();
    desk.installs_the_shim();
    let said = "gh: Not Found (HTTP 404)\n";
    desk.gh
        .answers("", &desk.captured("not-found").with("said", said));
    // This process starts the call, so only a marker naming it says the call is captured. By
    // the shim that is this call's parent, and on Windows, past `gh.cmd`'s `cmd.exe`, the
    // parent of that.
    let own = std::process::id();
    for (marker, recorded) in [
        (format!("{own}:-"), 0),
        (format!("{own}:=1"), 0),
        (format!("{own}:garbage"), 1),
        (format!("{own}"), 1),
        ("soon:-".to_owned(), 1),
        ("1:-".to_owned(), 1),
    ] {
        let mut directly = desk.onevcs();
        directly.args(["gh", "api", "it"]).stdin(Stdio::null());
        for mut call in [desk.shim(&["api", "it"]), directly] {
            let call = run(call.env("ONEVCS_USAGE_CAPTURED_BY", &marker));
            assert_eq!(text(&call.stderr), said, "{marker}");
            assert_eq!(desk.records().len(), recorded, "{marker}");
            desk.forgets();
        }
    }
}

/// Windows alone has a status wider than a byte, and one whose low byte is 0 is no success.
#[cfg(windows)]
#[test]
fn a_status_wider_than_a_byte_is_passed_on_whole() {
    let desk = Desk::new();
    desk.gh
        .answers("", &Answer::default().with("status", "256"));
    let ran = run(desk
        .onevcs()
        .args(["gh", "api", "user"])
        .stdin(Stdio::null()));
    assert_eq!(ran.status.code(), Some(256), "{ran:?}");
}

#[test]
fn what_follows_gh_is_gh_s_own_whatever_onevcs_would_make_of_it() {
    let desk = Desk::new();
    desk.gh.answers("", &Answer::default());
    for arguments in [
        &["--help"][..],
        &["--", "--version"],
        &["api", "--", "-x", "--json"],
        &[],
    ] {
        let ran = run(desk.onevcs().arg("gh").args(arguments).stdin(Stdio::null()));
        assert!(ran.status.success(), "{ran:?}");
        assert_eq!(text(&ran.stdout), "", "nothing of onevcs's own is printed");
    }
    let calls = desk.gh.calls();
    assert_eq!(calls, ["--help", "-- --version", "api -- -x --json", ""]);
    // What it reads of its own environment never stops a `gh`.
    let ran = run(desk
        .onevcs()
        .args(["gh", "--version"])
        .env("ONEVCS_GIT_TIMEOUT", "soon"));
    assert!(ran.status.success(), "{ran:?}");
}
