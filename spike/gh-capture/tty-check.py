"""spike-gh-capture: does piping gh's stderr change what a person at a terminal sees?

Runs each case under a pseudo-terminal (stdin, stdout and stderr all the terminal, as a
person's shell gives them) directly and through ghcap, whose own stderr is the terminal
but which hands gh a pipe for stderr. Records the terminal transcript and exit status of
each, and for the prompting case sends Ctrl-C once the prompt has had time to appear.

    python3 -I spike/gh-capture/tty-check.py <out-dir>

Writes <case>.{direct,captured}.txt (raw terminal bytes) and prints one TSV row per case.
"""

import json
import os
import pty
import re
import select
import signal
import subprocess
import sys
import tempfile
import time

HERE = os.path.dirname(os.path.abspath(__file__))
GHCAP = os.path.join(HERE, "..", "..", "target", "release", "ghcap")
OUT = sys.argv[1]
os.makedirs(OUT, exist_ok=True)

# A scratch clone with two GitHub remotes: `gh repo set-default` must ask which one.
scratch = tempfile.mkdtemp(prefix="ghcap-tty-")
subprocess.run(["git", "init", "-q", scratch], check=True)
for name, url in [
    ("origin", "https://github.com/nickderobertis/onevcs.git"),
    ("upstream", "https://github.com/nickderobertis/onetaskgraph.git"),
]:
    subprocess.run(["git", "-C", scratch, "remote", "add", name, url], check=True)

CASES = [
    # (id, argv, cwd, send-after-seconds or None, what we look for in the transcript)
    ("prompt-set-default", ["repo", "set-default"], scratch, 6.0, "Which repository"),
    ("pr-list-spinner", ["pr", "list", "-R", "nickderobertis/onevcs", "--limit", "3"], None, None, None),
    ("pr-view-human", ["pr", "view", "771", "-R", "nickderobertis/onevcs"], None, None, None),
    ("not-found", ["api", "repos/nickderobertis/onevcs/nope"], None, None, None),
    ("auth-status", ["auth", "status"], None, None, None),
]

ANSI = re.compile(rb"\x1b\[[0-9;?]*[A-Za-z]|\x1b\][^\x07]*\x07")


def run(argv, cwd, send_after, log=None):
    env = dict(os.environ, GH_PAGER="cat", TERM="xterm-256color", COLUMNS="120", LINES="40")
    if log:
        env["GHCAP_LOG"] = log
    env.pop("GH_DEBUG", None)
    pid, fd = pty.fork()
    if pid == 0:
        if cwd:
            os.chdir(cwd)
        os.execvpe(argv[0], argv, env)
    buf = b""
    start = time.monotonic()
    sent = False
    while True:
        if send_after is not None and not sent and time.monotonic() - start > send_after:
            os.write(fd, b"\x03")
            sent = True
        r, _, _ = select.select([fd], [], [], 0.1)
        if r:
            try:
                data = os.read(fd, 65536)
            except OSError:
                break
            if not data:
                break
            buf += data
        if time.monotonic() - start > 60:
            os.kill(pid, signal.SIGKILL)
    _, status = os.waitpid(pid, 0)
    if os.WIFSIGNALED(status):
        code = f"signal {os.WTERMSIG(status)}"
    else:
        code = str(os.WEXITSTATUS(status))
    return buf, code


print("case\tdirect_exit\tcaptured_exit\ttranscript(ANSI kept)\ttranscript(ANSI stripped)\tlooked_for_in_direct\tlooked_for_in_captured\trecords(status/resource)")
for cid, argv, cwd, send_after, look in CASES:
    d, de = run(["gh", *argv], cwd, send_after)
    log = os.path.join(OUT, f"{cid}.captured.jsonl")
    if os.path.exists(log):
        os.unlink(log)
    c, ce = run([GHCAP, *argv], cwd, send_after, log)
    recs = [json.loads(l) for l in open(log)] if os.path.exists(log) else []
    statuses = ",".join(str(r.get("status", "-")) + "/" + str(r.get("resource", "-")) for r in recs)
    open(os.path.join(OUT, f"{cid}.direct.txt"), "wb").write(d)
    open(os.path.join(OUT, f"{cid}.captured.txt"), "wb").write(c)
    same_raw = "same" if d == c else "DIFF"
    same_plain = "same" if ANSI.sub(b"", d) == ANSI.sub(b"", c) else "DIFF"
    ld = "-" if look is None else str(look.encode() in d)
    lc = "-" if look is None else str(look.encode() in c)
    print(f"{cid}\t{de}\t{ce}\t{same_raw}\t{same_plain}\t{ld}\t{lc}\t{len(recs)}: {statuses}")
