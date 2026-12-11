"""spike-gh-capture: representative usage records, and what they cost to keep in git.

    python3 -I spike/gh-capture/records.py gen <n> > records.jsonl
    python3 -I spike/gh-capture/records.py ledger <n> <empty-dir> [<ships>]

`gen` writes <n> records shaped like ghcap's (the fields a request's debug output yields)
plus the attribution fields the plan's record carries (machine, CI job, caller, labels),
with values drawn from the distributions the corpus and the plan's sizing show: GraphQL
operations and REST routes the stack calls, many repositories and branches, 40% of a peak
hour refused after exhaustion. Seeded, so every run writes the same bytes.

`RECORDS_DROP=<field,...>` leaves those fields out, to measure a leaner record.

`ledger` writes <n> such records into a new git repository the way a ledger would hold
them — one JSON-lines segment per writer per hour, under `raw/<day>/<hour>/` — committed
over <ships> commits (default 144, a day of ten-minute ships), then runs `git gc
--aggressive` and prints raw and packed bytes per record as JSON.
"""

import json
import os
import random
import subprocess
import sys

OPS = [
    ("PullRequestByNumber", 30), ("PullRequestList", 12), ("PullRequestStatusChecks", 8),
    ("RepositoryInfo", 6), ("IssueList", 3), ("PullRequestProjectItems", 3),
    ("ViewerLogin", 2), ("RepositoryReleaseList", 1), ("SearchType_enumValues", 1),
]
REST = [
    ("GET", "/repos/{o}/{r}/pulls?head={o}:{b}&state=all", 40),
    ("GET", "/repos/{o}/{r}/commits/{sha}/check-runs?per_page=100", 8),
    ("GET", "/repos/{o}/{r}/actions/runs?branch={b}&per_page=5", 6),
    ("GET", "/repos/{o}/{r}/git/ref/heads/{b}", 6),
    ("GET", "/repos/{o}/{r}", 6),
    ("GET", "/repos/{o}/{r}/issues/{n}/comments?per_page=100", 5),
    ("POST", "/repos/{o}/{r}/issues/{n}/comments", 2),
    ("PATCH", "/repos/{o}/{r}/pulls/{n}", 1),
    ("GET", "/rate_limit", 3),
    ("GET", "/user", 1),
]
REPOS = [f"repo{i:02d}" for i in range(36)]
# RECORDS_DROP=request_id,pid measures a leaner record without the near-random fields.
DROP = [f for f in os.environ.get("RECORDS_DROP", "").split(",") if f]
WORDS = "usage fix sealed session verdict ledger publish spike budget report recover stop".split()


def pick(rng, weighted):
    total = sum(w for *_, w in weighted)
    x = rng.uniform(0, total)
    for item in weighted:
        x -= item[-1]
        if x <= 0:
            return item
    return weighted[-1]


def branch(rng):
    return f"nick/{rng.choice(WORDS)}-{rng.choice(WORDS)}-2026-{rng.randint(10, 12)}-{rng.randint(1, 28):02d}/{rng.choice(WORDS)}-{rng.choice(WORDS)}"


def record(rng, i, n, base_ts):
    ts = base_ts + i * (3600 * 24 // max(n, 1)) + rng.random()
    hour_ts = int(ts) - int(ts) % 3600
    refused = rng.random() < 0.4
    o, r = "nickderobertis", rng.choice(REPOS)
    machine = rng.choices(["host-a", "host-b", "host-c", "ci"], [70, 10, 5, 15])[0]
    caller = rng.choices(["onepipeline", "onevcs", "agent", "onefollowup", "onetaskgraph"], [45, 25, 15, 8, 7])[0]
    rec = {"v": 1, "at": f"2026-12-11T{int(ts) % 86400 // 3600:02d}:{int(ts) % 3600 // 60:02d}:{ts % 60:06.3f}Z",
           "tool": "gh", "machine": machine}
    if machine == "ci":
        rec["job"] = f"{r}/ci.yml/gate/{rng.randint(10**10, 10**11)}"
    rec.update({"caller": caller, "pid": rng.randint(1000, 4_000_000)})
    if rng.random() < 0.45:
        op = pick(rng, OPS)[0]
        rec.update({"cmd": rng.choice(["pr view", "pr list", "pr checks", "api graphql"]),
                    "method": "POST", "path": "/graphql", "op": op, "resource": "graphql"})
    else:
        m, p, _ = pick(rng, REST)
        rec.update({"cmd": "api", "method": m,
                    "path": p.format(o=o, r=r, b=branch(rng), n=rng.randint(1, 4000), sha="%040x" % rng.getrandbits(160)),
                    "resource": "core"})
    used = 5000 if refused else rng.randint(1, 4999)
    rec.update({"status": 403 if refused else rng.choices([200, 201, 404, 422], [90, 3, 6, 1])[0],
                "limit": 5000, "remaining": 5000 - used, "used": used, "reset": hour_ts + 3600,
                "ms": round(rng.lognormvariate(6.0, 0.4), 1),
                "request_id": "%04X:%06X:%07X:%07X:%08X" % tuple(rng.getrandbits(b) for b in (16, 24, 28, 28, 32)),
                "exit": 1 if refused else 0})
    labels = {}
    if caller in ("onepipeline", "agent"):
        labels["onepipeline.run"] = f"run-{rng.choice(WORDS)}-{rng.randint(1, 40)}"
        labels["onepipeline.node"] = f"{rng.choice(WORDS)}-{rng.choice(WORDS)}"
    if caller in ("onevcs", "onepipeline"):
        labels["onevcs.session"] = "s-%012x" % rng.getrandbits(48)
    if labels:
        rec["labels"] = labels
    for field in DROP:
        rec.pop(field, None)
    return rec


def gen(n, seed=20261211):
    rng = random.Random(seed)
    base = 1796947200  # 2026-12-11T00:00:00Z
    return [record(rng, i, n, base) for i in range(n)]


def git(cwd, *args):
    return subprocess.run(["git", "-C", cwd, *args], check=True, capture_output=True, text=True).stdout


def ledger(n, root, ships=144):
    os.makedirs(root, exist_ok=True)
    git(root, "init", "-q")
    git(root, "config", "user.email", "spike@example.invalid")
    git(root, "config", "user.name", "spike")
    git(root, "config", "commit.gpgsign", "false")
    recs = gen(n)
    raw = 0
    per_ship = (n + ships - 1) // ships
    for s in range(0, n, per_ship):
        for rec in recs[s:s + per_ship]:
            line = json.dumps(rec, separators=(",", ":")) + "\n"
            raw += len(line.encode())
            hh = rec["at"][11:13]
            seg = os.path.join(root, "raw", "2026-12-11", hh, f"{rec['machine']}.jsonl")
            os.makedirs(os.path.dirname(seg), exist_ok=True)
            with open(seg, "a") as f:
                f.write(line)
        git(root, "add", "-A")
        git(root, "commit", "-q", "-m", f"ship {s // per_ship}")
    git(root, "gc", "-q", "--aggressive", "--prune=now")
    packdir = os.path.join(root, ".git", "objects", "pack")
    packed = sum(os.path.getsize(os.path.join(packdir, f)) for f in os.listdir(packdir) if f.endswith(".pack"))
    idx = sum(os.path.getsize(os.path.join(packdir, f)) for f in os.listdir(packdir) if f.endswith(".idx"))
    loose = git(root, "count-objects", "-v").splitlines()[0]
    return {"records": n, "ships": ships, "raw_bytes": raw, "raw_bytes_per_record": round(raw / n, 1),
            "packed_bytes": packed, "packed_bytes_per_record": round(packed / n, 1),
            "idx_bytes": idx, "compression_ratio": round(raw / packed, 2) if packed else None,
            "after_gc": loose}


if __name__ == "__main__":
    cmd = sys.argv[1]
    if cmd == "gen":
        for rec in gen(int(sys.argv[2])):
            sys.stdout.write(json.dumps(rec, separators=(",", ":")) + "\n")
    elif cmd == "ledger":
        ships = int(sys.argv[4]) if len(sys.argv) > 4 else 144
        print(json.dumps(ledger(int(sys.argv[2]), sys.argv[3], ships)))
    else:
        sys.exit(f"unknown command {cmd!r}: gen | ledger")
