"""spike-gh-capture: the wall time ghcap adds to one gh invocation.

    python3 -I spike/gh-capture/overhead.py standin <n> <scratch-dir>
    python3 -I spike/gh-capture/overhead.py real <n> <scratch-dir> [rate_limit|pulls]
    python3 -I spike/gh-capture/overhead.py debugcost <n>

`standin` alternates <n> invocations of the local stand-in (`ghstand`, which prints one
real request's GH_DEBUG=api lines and exits) called directly with <n> of the same through
ghcap, whose record log already holds 20,000 records (the peak hour's pending segment).
`real` alternates <n> real `gh api rate_limit` calls (uncharged) — or, with `pulls`, a
charged `repos/<owner>/<repo>/pulls?head=…` — directly and through ghcap. Both print JSON:
the direct and captured wall-time distributions, the per-pair difference (captured minus
direct), and ghcap's own time outside gh (before spawn, after gh's exit) from its
GHCAP_TIMING instrumentation, all in milliseconds, with load1 before and after.
"""

import json
import os
import statistics
import subprocess
import sys
import time

HERE = os.path.dirname(os.path.abspath(__file__))
REL = os.path.join(HERE, "..", "..", "target", "release")
GHCAP, GHSTAND = os.path.join(REL, "ghcap"), os.path.join(REL, "ghstand")


def pct(xs, p):
    xs = sorted(xs)
    k = (len(xs) - 1) * p / 100
    lo = int(k)
    hi = min(lo + 1, len(xs) - 1)
    return xs[lo] + (xs[hi] - xs[lo]) * (k - lo)


def dist(xs):
    return {"n": len(xs), "median": round(statistics.median(xs), 3), "p95": round(pct(xs, 95), 3),
            "min": round(min(xs), 3), "max": round(max(xs), 3)}


def timed(argv, env):
    t = time.perf_counter_ns()
    subprocess.run(argv, env=env, stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    return (time.perf_counter_ns() - t) / 1e6


def cpu_ms(argv, env):
    """Wall and user+system CPU milliseconds of one child, from wait4's rusage."""
    t = time.perf_counter_ns()
    p = subprocess.Popen(argv, env=env, stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    _, _, ru = os.wait4(p.pid, 0)
    return (time.perf_counter_ns() - t) / 1e6, (ru.ru_utime + ru.ru_stime) * 1000


def debugcost(n):
    """gh's own extra CPU for GH_DEBUG=api (it pretty-prints every body to stderr), over a
    call with a large response: `gh pr checks` on a merged pull request (4 GraphQL requests,
    about 1,300 debug lines). Spends about 2 GraphQL points per invocation."""
    args = ["gh", "pr", "checks", "770", "-R", "nickderobertis/onevcs"]
    base = dict(os.environ)
    base.pop("GH_DEBUG", None)
    plain, debug = [], []
    for i in range(n):
        order = [(plain, base), (debug, dict(base, GH_DEBUG="api"))]
        for acc, env in (order if i % 2 == 0 else order[::-1]):
            acc.append(cpu_ms(args, env))
    print(json.dumps({
        "mode": "debugcost", "args": args[1:], "pairs": n,
        "cpu_ms_plain": dist([c for _, c in plain]), "cpu_ms_gh_debug_api": dist([c for _, c in debug]),
        "wall_ms_plain": dist([w for w, _ in plain]), "wall_ms_gh_debug_api": dist([w for w, _ in debug]),
        "added_cpu_ms_median": round(statistics.median([c for _, c in debug]) - statistics.median([c for _, c in plain]), 3),
    }, indent=1))


def main():
    if sys.argv[1] == "debugcost":
        return debugcost(int(sys.argv[2]))
    mode, n, scratch = sys.argv[1], int(sys.argv[2]), sys.argv[3]
    os.makedirs(scratch, exist_ok=True)
    log = os.path.join(scratch, "pending-segment.jsonl")
    timing = os.path.join(scratch, "ghcap-timing.txt")
    for f in (log, timing):
        if os.path.exists(f):
            os.unlink(f)
    with open(log, "w") as f:
        subprocess.run([sys.executable, "-I", os.path.join(HERE, "records.py"), "gen", "20000"], stdout=f, check=True)
    base = dict(os.environ)
    base.pop("GH_DEBUG", None)
    cap_env = dict(base, GHCAP_LOG=log, GHCAP_TIMING=timing)
    if mode == "standin":
        args = ["api", "rate_limit"]
        direct_argv = [GHSTAND, *args]
        direct_env = dict(base, GH_DEBUG="api")  # the stand-in prints its debug lines only when asked
        cap_env["GHCAP_GH"] = GHSTAND
        warm = 20
    elif mode == "real":
        which = sys.argv[4] if len(sys.argv) > 4 else "rate_limit"
        args = ["api", "rate_limit"] if which == "rate_limit" else \
            ["api", "repos/nickderobertis/onevcs/pulls?head=nickderobertis:main&state=all&per_page=5"]
        direct_argv, direct_env = ["gh", *args], base
        warm = 1
    else:
        sys.exit("mode: standin | real")
    load_before = os.getloadavg()[0]
    for _ in range(warm):
        timed(direct_argv, direct_env)
        timed([GHCAP, *args], cap_env)
    if os.path.exists(timing):
        os.unlink(timing)
    lines_before = sum(1 for _ in open(log))
    direct, captured = [], []
    for i in range(n):
        # Alternate which goes first so drift on the host lands on both sides.
        if i % 2 == 0:
            direct.append(timed(direct_argv, direct_env))
            captured.append(timed([GHCAP, *args], cap_env))
        else:
            captured.append(timed([GHCAP, *args], cap_env))
            direct.append(timed(direct_argv, direct_env))
    load_after = os.getloadavg()[0]
    own = [sum(int(x) for x in l.split()) / 1000 for l in open(timing)]
    pre = [int(l.split()[0]) / 1000 for l in open(timing)]
    post = [int(l.split()[1]) / 1000 for l in open(timing)]
    print(json.dumps({
        "mode": mode, "args": args, "pairs": n, "load1_before": load_before, "load1_after": load_after,
        "records_appended": sum(1 for _ in open(log)) - lines_before,
        "direct_ms": dist(direct), "captured_ms": dist(captured),
        "added_ms_per_pair": dist([c - d for c, d in zip(captured, direct)]),
        "added_ms_median_of_captured_minus_median_of_direct": round(statistics.median(captured) - statistics.median(direct), 3),
        "ghcap_own_ms": dist(own), "ghcap_before_spawn_ms": dist(pre), "ghcap_after_exit_ms": dist(post),
    }, indent=1))


main()
