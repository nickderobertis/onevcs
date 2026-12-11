#!/usr/bin/env bash
# spike-gh-capture: does a git push over HTTPS spend the account's REST (core) or GraphQL
# quota? Pushes a throwaway branch <n> times, each a new commit, to PUSH_REPO (owner/name,
# given in the environment so the tree never names it), reading `GET /rate_limit` — which
# GitHub does not charge — before and after each push, then again after an idle control
# interval as long as that push took. Deletes the branch at the end. Git authenticates
# through whatever credential helper the host configures (on this host, gh's).
#
#   PUSH_REPO=<owner/name> spike/gh-capture/push-probe.sh <n> <out.tsv>
#
# Writes one TSV row per reading and prints the summary: per push and per control interval,
# how far core and GraphQL `used` moved, skipping any pair that straddles a window reset.
set -euo pipefail
n=${1:?usage: push-probe.sh <n> <out.tsv>}; out=${2:?usage: push-probe.sh <n> <out.tsv>}
repo=${PUSH_REPO:?set PUSH_REPO=<owner/name>}
url="https://github.com/$repo.git"
branch="spike-gh-capture-push-probe-$(date -u +%Y%m%d%H%M%S)"
work=$(mktemp -d); trap 'rm -rf "$work"' EXIT
git -C "$work" init -q
git -C "$work" -c user.name=spike -c user.email=spike@example.invalid -c commit.gpgsign=false \
  commit -q --allow-empty -m "spike-gh-capture push probe: throwaway, deleted after"

read_rl() { # phase iteration
  gh api rate_limit --jq "[\"$2\", \"$1\", (now|floor), .resources.core.used, .resources.graphql.used, .resources.core.reset, .resources.graphql.reset] | @tsv"
}
printf 'iteration\tphase\tunix\tcore_used\tgraphql_used\tcore_reset\tgraphql_reset\n' >"$out"
for i in $(seq 1 "$n"); do
  read_rl before-push "$i" >>"$out"
  git -C "$work" -c user.name=spike -c user.email=spike@example.invalid -c commit.gpgsign=false \
    commit -q --allow-empty -m "probe $i"
  t=$(date +%s.%N)
  git -C "$work" push -q --force "$url" "HEAD:refs/heads/$branch" 2>/dev/null
  d=$(echo "$(date +%s.%N) - $t" | bc)
  read_rl after-push "$i" >>"$out"
  sleep "$d"
  read_rl after-idle "$i" >>"$out"
done
git -C "$work" push -q "$url" --delete "$branch" 2>/dev/null
echo "deleted $branch" >&2

python3 -I - "$out" <<'PY'
import csv, sys, json
rows = list(csv.DictReader(open(sys.argv[1]), delimiter="\t"))
by = {}
for r in rows:
    by.setdefault(r["iteration"], {})[r["phase"]] = r
def delta(a, b, k):
    same_window = a["core_reset"] == b["core_reset"] and a["graphql_reset"] == b["graphql_reset"]
    return int(b[k]) - int(a[k]) if same_window else None
res = {"push_core": [], "push_graphql": [], "idle_core": [], "idle_graphql": [], "straddled_reset": 0}
for it, ph in sorted(by.items(), key=lambda x: int(x[0])):
    for name, a, b in (("push", ph["before-push"], ph["after-push"]), ("idle", ph["after-push"], ph["after-idle"])):
        for k, key in (("core", "core_used"), ("graphql", "graphql_used")):
            d = delta(a, b, key)
            if d is None:
                res["straddled_reset"] += 1
            else:
                res[f"{name}_{k}"].append(d)
summary = {k: (v if isinstance(v, int) else {"intervals": len(v), "sum": sum(v), "max": max(v, default=0),
           "nonzero": sum(1 for x in v if x)}) for k, v in res.items()}
print(json.dumps(summary, indent=1))
PY
