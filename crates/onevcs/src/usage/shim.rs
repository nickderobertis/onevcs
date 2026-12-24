//! The `gh` that stands in front of the real one so that its requests are recorded.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};

use crate::error::{self, Error, Result};
use crate::home;

/// Every shim says this in its first lines, and nothing without it is one.
const MARK: &str = "onevcs usage shim: 'onevcs usage shim remove' deletes this file";
/// No shim is longer. The real `gh` is tens of megabytes, and is not read to find out.
const LONGEST: u64 = 16 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Script {
    /// `gh`, for a POSIX shell. Git for Windows runs one too.
    Posix,
    /// `gh.cmd`, for everything else on Windows.
    Batch,
}

const SCRIPTS: &[Script] = if cfg!(windows) {
    &[Script::Posix, Script::Batch]
} else {
    &[Script::Posix]
};

impl Script {
    fn name(self) -> &'static str {
        match self {
            Self::Posix => "gh",
            Self::Batch => "gh.cmd",
        }
    }

    fn running(self, onevcs: &str) -> String {
        match self {
            Self::Posix => {
                let path = onevcs.replace('\'', r"'\''");
                // The shell Git for Windows runs reads a backslash as its own.
                let path = if cfg!(windows) {
                    path.replace('\\', "/")
                } else {
                    path
                };
                POSIX
                    .replace("@MARK@", MARK)
                    .replace("@LONGEST@", &LONGEST.to_string())
                    .replace("@ABSOLUTE@", ABSOLUTE)
                    .replace("@SLASHED@", SLASHED)
                    .replace("@ONEVCS@", &path)
            }
            Self::Batch => BATCH
                .replace("@MARK@", MARK)
                .replace("@LONGEST@", &LONGEST.to_string())
                .replace("@ONEVCS@", &onevcs.replace('%', "%%"))
                .replace('\n', "\r\n"),
        }
    }
}

/// The `case` patterns an absolute path matches in [`POSIX`]. A drive is one only where the
/// script runs under Git for Windows: on any other host `C:/tools/gh` names a directory `C:`
/// below wherever the shim was started, which is a relative path like any other.
const ABSOLUTE: &str = if cfg!(windows) {
    r"/* | [A-Za-z]:[\\/]*"
} else {
    "/*"
};

/// Git for Windows' shell looks a name with no `/` in it up on `PATH`, `C:\tools\gh.exe` too, so
/// there [`POSIX`] writes the last separator of an override as one.
const SLASHED: &str = if cfg!(windows) {
    r"
case $real in *\\*) real=${real%\\*}/${real##*\\} ;; esac"
} else {
    ""
};

/// The shim for a POSIX shell. While the `onevcs` that installed it is there it records through
/// it; once that is gone it runs the first `gh` on `PATH` that is neither in its own directory
/// nor a shim, so that removing an `onevcs` never takes every `gh` on the host with it.
/// `ONEVCS_USAGE_REAL_GH` names that `gh` here as it does to `onevcs gh`. Only the shell's own
/// builtins are used past that point, because a `PATH` holding nothing but this directory has
/// no `grep` to run, and a mark check that could not run would hand this script itself back.
/// `not_gh` is [`is_shim`] in those builtins, and true too of a file it cannot read, which may be
/// a shim: the mark on any line of a file of at most
/// [`LONGEST`] bytes, read no further than that, so the real `gh` costs one long line at most.
/// It counts bytes as `is_shim` does, so it runs in a subshell under `LC_ALL=C`, and a last line
/// with no newline after it counts no newline.
const POSIX: &str = r##"#!/bin/sh
# @MARK@
onevcs='@ONEVCS@'
if [ -f "$onevcs" ] && [ -x "$onevcs" ]; then
    exec "$onevcs" gh "$@"
fi
not_gh() (
    LC_ALL=C
    [ -r "$1" ] || exit 0
    size=0 found= last=
    while [ -z "$last" ]; do
        if IFS= read -r line; then
            size=$((size + ${#line} + 1))
        elif [ -n "$line" ]; then
            size=$((size + ${#line})) last=1
        else
            break
        fi
        [ "$size" -le @LONGEST@ ] || exit 1
        case $line in *"@MARK@"*) found=1 ;; esac
    done <"$1" 2>/dev/null
    [ -n "$found" ]
)
real=${ONEVCS_USAGE_REAL_GH:-}@SLASHED@
if [ -n "$real" ]; then
    case $real in
    @ABSOLUTE@)
        if [ -f "$real" ] && [ -x "$real" ] && ! not_gh "$real"; then
            exec "$real" "$@"
        fi
        ;;
    esac
    echo "gh: $onevcs, which this shim records through, is gone, and ONEVCS_USAGE_REAL_GH ($ONEVCS_USAGE_REAL_GH) is not the GitHub CLI" >&2
    exit 127
fi
case $0 in */*) here=${0%/*} ;; *) here=. ;; esac
here=$(cd -P -- "$here" 2>/dev/null && pwd -P)
set -f
IFS=:
for directory in $PATH; do
    directory=${directory:-.}
    candidate="$directory/gh"
    if [ -f "$candidate" ] && [ -x "$candidate" ] && [ "$(cd -P -- "$directory" 2>/dev/null && pwd -P)" != "$here" ] && ! not_gh "$candidate"; then
        exec "$candidate" "$@"
    fi
done
echo "gh: $onevcs, which this shim records through, is gone, and there is no other gh on PATH; 'onevcs usage shim remove --dir $here' deletes this shim" >&2
exit 127
"##;

/// The same for `cmd.exe`: `findstr`, by its own path for the reason above, reads a candidate
/// for the mark, and the directory the script is in (`%~dp0`) is passed over. An override is
/// held to what `onevcs gh` holds it to — an absolute path to a file that is no shim. Its first
/// characters say whether it is absolute, as `%%~f` would spell a short name (`PROGRA~1`) out and
/// differ from it. A share's (`\\`) has no journey: one needs a file share, which only an
/// administrator can make, to reach the comparison a drive's journeys already drive.
///
/// Either is run where it is longer than [`LONGEST`] bytes, unread, as [`is_shim`] takes it, and
/// otherwise only where `findstr` finds no mark in it and then finds a line in it: `findstr`
/// answers 1 for a file it could not open as it does for one without the mark, so only the second
/// says that the file was read. The names are [`real_gh`]'s, in its order within each directory,
/// so a `gh` that is a `gh.cmd` or `gh.bat` wrapper still runs. It is run without `call`, which
/// would expand a `%` or a `^` in its arguments a second time: a batch file then takes this one's
/// place and ends it, with its own exit status. An executable's status is handed on by
/// `exit /b %errorlevel%`, on a line of its own so it is expanded after the command ran: a bare
/// `exit /b` does not reliably give it to the `cmd /c` that started the script.
const BATCH: &str = r##"@echo off
rem @MARK@
if not exist "@ONEVCS@" goto gone
if exist "@ONEVCS@\*" goto gone
"@ONEVCS@" gh %*
exit /b %errorlevel%
:gone
setlocal
set "findstr=%SystemRoot%\System32\findstr.exe"
set "real=%ONEVCS_USAGE_REAL_GH%"
if not defined real goto search
if not "%real:~1,2%"==":\" if not "%real:~1,2%"==":/" if not "%real:~0,2%"=="\\" goto refused
if not exist "%real%" goto refused
if exist "%real%\*" goto refused
for %%F in ("%real%") do if %%~zF gtr @LONGEST@ goto run
"%findstr%" /m /c:"@MARK@" "%real%" >nul 2>nul && goto refused
"%findstr%" /m /r "^" "%real%" >nul 2>nul && goto run
:refused
echo gh: "@ONEVCS@", which this shim records through, is gone, and ONEVCS_USAGE_REAL_GH ("%real%") is not the GitHub CLI 1>&2
exit /b 127
:search
for %%D in ("%PATH:;=" "%") do if not defined real for %%N in (gh.exe gh.cmd gh.bat) do if not defined real if exist "%%~D\%%N" if not exist "%%~D\%%N\*" if /i not "%%~fD\"=="%~dp0" call :consider "%%~D\%%N"
if defined real goto run
echo gh: "@ONEVCS@", which this shim records through, is gone, and there is no other gh on PATH 1>&2
exit /b 127
:run
endlocal & "%real%" %*
exit /b %errorlevel%
:consider
if %~z1 gtr @LONGEST@ goto take
"%findstr%" /m /c:"@MARK@" %1 >nul 2>nul && exit /b
"%findstr%" /m /r "^" %1 >nul 2>nul && goto take
exit /b
:take
set "real=%~1"
exit /b
"##;

/// Whether the file at `path` is one [`install`] wrote.
pub(super) fn is_shim(path: &Path) -> bool {
    std::fs::metadata(path).is_ok_and(|file| file.is_file() && file.len() <= LONGEST)
        && std::fs::read(path)
            .is_ok_and(|text| text.windows(MARK.len()).any(|at| at == MARK.as_bytes()))
}

/// Whether anything is at `path`, a link to nothing included.
fn is_there(path: &Path) -> bool {
    path.symlink_metadata().is_ok()
}

fn not_ours(path: &Path, refused: &str) -> Error {
    error::invalid(format!(
        "{} is a gh that 'onevcs usage shim install' did not write, so it was not {refused}; \
         name another directory with --dir",
        path.display()
    ))
}

/// Writes the shim into `directory`, making it where it is not there, and answers the files
/// written. One already there is written again; anything else by either name is refused before
/// a file is touched.
pub(super) fn install(directory: &Path) -> Result<Vec<PathBuf>> {
    let onevcs = std::env::current_exe().map_err(|cause| {
        error::invalid(format!(
            "cannot tell where this onevcs is installed: {cause}"
        ))
    })?;
    let onevcs = onevcs.to_str().ok_or_else(|| {
        error::invalid(format!(
            "this onevcs is installed at {}, which is not UTF-8, so no script can name it",
            onevcs.display()
        ))
    })?;
    let files: Vec<(PathBuf, Script)> = SCRIPTS
        .iter()
        .map(|script| (directory.join(script.name()), *script))
        .collect();
    if let Some((path, _)) = files
        .iter()
        .find(|(path, _)| is_there(path) && !is_shim(path))
    {
        return Err(not_ours(path, "replaced"));
    }
    home::ensure_dir(directory)?;
    for (path, script) in &files {
        put(directory, path, &script.running(onevcs))?;
    }
    Ok(files.into_iter().map(|(path, _)| path).collect())
}

/// Puts an executable file of `text` at `path` in one step, so that no `gh` started meanwhile
/// runs part of one.
fn put(directory: &Path, path: &Path, text: &str) -> Result<()> {
    use std::io::Write as _;

    let mut file = tempfile::Builder::new()
        .prefix(".gh-")
        .tempfile_in(directory)
        .map_err(error::at("write into", directory))?;
    file.write_all(text.as_bytes())
        .map_err(error::at("write", path))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        file.as_file()
            .set_permissions(std::fs::Permissions::from_mode(0o755))
            .map_err(error::at("make executable", path))?;
    }
    file.persist(path)
        .map(drop)
        .map_err(|failed| error::at("write", path)(failed.error))
}

/// Deletes the shim from `directory` and answers the files deleted: none where there was
/// none. A `gh` that is not one is left, and refused where it is all there is.
pub(super) fn remove(directory: &Path) -> Result<Vec<PathBuf>> {
    let there: Vec<PathBuf> = SCRIPTS
        .iter()
        .map(|script| directory.join(script.name()))
        .filter(|path| is_there(path))
        .collect();
    let (ours, others): (Vec<PathBuf>, Vec<PathBuf>) =
        there.into_iter().partition(|path| is_shim(path));
    if let (true, Some(other)) = (ours.is_empty(), others.first()) {
        return Err(not_ours(other, "removed"));
    }
    for path in &ours {
        std::fs::remove_file(path).map_err(error::at("delete", path))?;
    }
    Ok(ours)
}

/// The first `gh` on `PATH` that is no shim.
pub(super) fn real_gh() -> Option<PathBuf> {
    let names: &[&str] = if cfg!(windows) {
        &["gh.exe", "gh.cmd", "gh.bat"]
    } else {
        &["gh"]
    };
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path)
        .flat_map(|directory| {
            names
                .iter()
                .map(move |name| directory.join(OsStr::new(name)))
        })
        .find(|candidate| is_runnable(candidate) && !is_shim(candidate))
}

#[cfg(unix)]
fn is_runnable(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt as _;
    std::fs::metadata(path)
        .is_ok_and(|file| file.is_file() && file.permissions().mode() & 0o111 != 0)
}

#[cfg(not(unix))]
fn is_runnable(path: &Path) -> bool {
    path.is_file()
}
