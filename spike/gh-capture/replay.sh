#!/usr/bin/env bash
# spike-gh-capture: replay each captured gh stderr (<case>.c.raw from corpus.sh) through
# ghcap over the local stand-in, offline, and compare the filtered stderr with what ghcap
# relayed live (<case>.c.err); print the request count and the records' key fields.
#   spike/gh-capture/replay.sh <corpus-dir> [...]
set -uo pipefail
here=$(cd -- "$(dirname -- "$0")" && pwd)
B="$here/../../target/release"
tmp=$(mktemp -d); trap 'rm -rf "$tmp"' EXIT
printf 'case\treplayed_filter_vs_live_captured_stderr\tdebug_requests\trecords\tambiguous\tcached\tstatus/resource/op per record\n'
for dir in "$@"; do
  for raw in "$dir"/*.c.raw; do
    id=$(basename "$raw" .c.raw)
    GHSTAND_FIXTURE="$raw" GHCAP_GH="$B/ghstand" GHCAP_LOG="$tmp/$id.jsonl" "$B/ghcap" >/dev/null 2>"$tmp/$id.err"
    cmp -s "$tmp/$id.err" "$dir/$id.c.err" && r=same || r=DIFF
    n=$(grep -c '^\* Request at ' "$raw")
    touch "$tmp/$id.jsonl"
    python3 -I - "$tmp/$id.jsonl" "$id" "$r" "$n" <<'PY'
import json, sys
recs = [json.loads(l) for l in open(sys.argv[1])]
amb = sum(1 for r in recs if r.get("ambiguous")); cached = sum(1 for r in recs if r.get("cached"))
detail = " ".join(f'{r.get("method","?")}:{r.get("status","-")}/{r.get("resource","-")}/{r.get("op","-")}' for r in recs)
print("\t".join([sys.argv[2], sys.argv[3], sys.argv[4], str(len(recs)), str(amb), str(cached), detail]))
PY
  done
done
