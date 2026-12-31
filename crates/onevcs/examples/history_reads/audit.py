#!/usr/bin/env python3
"""Aggregates of a state root the spike's designs rest on. Prints counts alone, names nothing.

  audit.py HOME    how streams name what they are about, and which checkouts refuse proofs
"""
import collections, glob, json, os, subprocess, sys

home = sys.argv[1]
streams = collections.Counter()
for path in glob.glob(home + "/streams/*.ndjson"):
    identity = branch = None
    other = False
    for line in open(path, errors="replace"):
        try:
            event = json.loads(line)
        except ValueError:
            streams["with a torn line"] += 1
            continue
        payload = event.get("payload") or {}
        said, named = (event.get("labels") or {}).get("identity"), payload.get("branch")
        identity, branch = identity or said, branch or named
        if event.get("kind") in ("branch-retired", "change-opened", "change-merged", "merge-completed"):
            other |= bool(named and named != branch) or bool(said and said != identity)
    streams["all"] += 1
    streams["naming no identity or no branch"] += not (identity and branch)
    streams["recording a landing, change or retirement of a branch other than their first"] += other
print("streams", dict(streams))

# recovery_cache.rs's admitted keys, as `prefix` states them.
PREFIXES = ("remote.", "branch.", "user.", "advice.", "credential.", "http.", "receive.", "pull.", "push.", "gist.", "filter.")
KEYS = set("core.repositoryformatversion core.filemode core.editor core.bare core.logallrefupdates core.symlinks core.ignorecase core.precomposeunicode init.defaultbranch commit.gpgsign maintenance.auto core.hookspath safe.directory gc.auto gc.pruneexpire lfs.storage".split())
paths = {c["path"] for c in json.load(open(home + "/registry.json"))["checkouts"].values()}
paths |= {json.load(open(f)).get("clone") or "" for f in glob.glob(home + "/sessions/*.json")}
read = refusing = 0
by_key = collections.Counter()
for path in filter(os.path.isdir, paths):
    listed = subprocess.run(["git", "-C", path, "config", "--list", "--name-only"], capture_output=True, text=True)
    if listed.returncode:
        continue
    read += 1
    refused = {k for k in listed.stdout.lower().split() if not k.startswith(PREFIXES) and k not in KEYS}
    refusing += bool(refused)
    by_key.update({k.split(".")[0] + ".*." + k.rsplit(".", 1)[1] if k.count(".") > 1 else k for k in refused})
print("checkouts", read, "refusing every proof", refusing, dict(by_key))
