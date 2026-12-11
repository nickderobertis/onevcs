#!/usr/bin/env bash
# spike-gh-capture: run each invocation of the corpus directly and through ghcap, and
# compare stdout bytes, exit status and (filtered) stderr; count the requests gh's own
# debug output showed against the records ghcap produced.
#
#   spike/gh-capture/corpus.sh <out-dir> [case-id ...]
#
# Needs: a release build (`cargo build --release --offline` in spike/gh-capture), gh signed
# in, and PENDING_PR=<owner/repo>#<n> naming a pull request with a pending check for the
# `pr-checks-pending` case (skipped, and said so, when unset). Run while the core window is
# spent, the REST cases are refused (403, `statuses` column) and show the exhausted shape. Prints one TSV row per case
# and writes <out-dir>/<case>.{d,c}.{out,err}, <case>.c.raw (gh's unfiltered stderr) and
# <case>.c.jsonl (records). Output files may hold live API data: keep them out of the tree.
set -uo pipefail
here=$(cd -- "$(dirname -- "$0")" && pwd)
ghcap="$here/../../target/release/ghcap"
out=${1:?usage: corpus.sh <out-dir> [case-id ...]}
shift
mkdir -p "$out"
R=nickderobertis/onevcs

declare -a ids=() cmds=()
add() { ids+=("$1"); cmds+=("$2"); }
add rest-query        "api 'repos/$R/pulls?head=nickderobertis:main&state=all&per_page=5'"
add rest-paginate     "api --paginate 'repos/$R/labels?per_page=5'"
add graphql           "api graphql -f query='query ViewerLogin { viewer { login } }'"
add graphql-paginate  "api graphql --paginate -f query='query Tags(\$endCursor: String) { repository(owner: \"nickderobertis\", name: \"onevcs\") { refs(refPrefix: \"refs/tags/\", first: 100, after: \$endCursor) { nodes { name } pageInfo { hasNextPage endCursor } } } }'"
add pr-view-json      "pr view 771 -R $R --json number,title,state,headRefName"
add pr-view-human     "pr view 771 -R $R"
add pr-view-missing   "pr view 999999 -R $R"
add pr-list           "pr list -R $R --state merged --limit 5"
add pr-list-json      "pr list -R $R --state all --limit 3 --json number,headRefName"
add pr-checks-done    "pr checks 770 -R $R"
add pr-checks-pending "PENDING"
add pr-diff           "pr diff 770 -R $R"
add not-found         "api repos/$R/nope"
add auth-status       "auth status"
add auth-token        "auth token"
add version           "--version"
add usage-error       "api"
add rest-jq           "api repos/$R --jq .default_branch"
add rest-include      "api -i repos/$R/git/ref/heads/main"
add raw-content       "api repos/$R/contents/LICENSE -H 'Accept: application/vnd.github.raw'"
add rest-post         "api -X POST markdown -f text='**spike**'"
add run-list          "run list -R $R --limit 3"
add repo-view         "repo view $R --json name,visibility"
add release-list      "release list -R $R --limit 3"
add issue-list        "issue list -R $R --limit 3"
add search            "search prs --owner nickderobertis --state closed --limit 3 --json number"
add rate-limit        "api rate_limit --jq .rate.limit"

want=" $* "
# Per-run values two separate requests never share: GitHub request ids and timestamps in
# messages and headers, rate-limit counters, durations.
mask() {
  sed -E -e 's/request ID [0-9A-F:]+/request ID <id>/g' -e 's/[0-9]{4}-[0-9]{2}-[0-9]{2} [0-9:]{8} UTC/<time>/g' \
    -e 's/^(Date|Content-Length|X-Github-Request-Id|X-Ratelimit-(Remaining|Used|Reset)): .*/\1: <v>/I' \
    -e 's/"(remaining|used|reset)": ?[0-9]+/"\1": <n>/g' "$1"
}
printf 'case\tdirect_exit\tcaptured_exit\tstdout\tstderr\tdebug_requests\trecords\tstatuses\tnote\n'
for i in "${!ids[@]}"; do
  id=${ids[$i]} cmd=${cmds[$i]}
  [ $# -gt 0 ] && [[ $want != *" $id "* ]] && continue
  if [ "$cmd" = PENDING ]; then
    if [ -z "${PENDING_PR:-}" ]; then
      printf '%s\t-\t-\t-\t-\t-\t-\t-\tskipped: PENDING_PR unset\n' "$id"; continue
    fi
    cmd="pr checks ${PENDING_PR#*#} -R ${PENDING_PR%#*}"
  fi
  rm -f "$out/$id".*
  eval "gh $cmd" >"$out/$id.d.out" 2>"$out/$id.d.err" </dev/null; de=$?
  log="$out/$id.c.jsonl" tee="$out/$id.c.raw"
  eval "env GHCAP_LOG=\"\$log\" GHCAP_TEE=\"\$tee\" \"\$ghcap\" $cmd" \
    >"$out/$id.c.out" 2>"$out/$id.c.err" </dev/null; ce=$?
  so=same; cmp -s "$out/$id.d.out" "$out/$id.c.out" || {
    so=DIFF; cmp -s <(mask "$out/$id.d.out") <(mask "$out/$id.c.out") && so="per-run values only"; }
  se=same; cmp -s "$out/$id.d.err" "$out/$id.c.err" || {
    se=DIFF; cmp -s <(mask "$out/$id.d.err") <(mask "$out/$id.c.err") && se="per-run values only"; }
  st=$(grep -ohE '"status":[0-9]+' "$out/$id.c.jsonl" 2>/dev/null | cut -d: -f2 | paste -sd, -)
  dbg=$(grep -c '^\* Request at ' "$out/$id.c.raw" 2>/dev/null); dbg=${dbg:-0}
  rec=$(cat "$out/$id.c.jsonl" 2>/dev/null | wc -l)
  note=""
  [ "$id" = auth-token ] && note="stdout compared by cmp only; never printed"
  printf '%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\n' "$id" "$de" "$ce" "$so" "$se" "$dbg" "$rec" "${st:--}" "$note"
done
