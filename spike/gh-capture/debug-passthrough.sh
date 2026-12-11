#!/usr/bin/env bash
# spike-gh-capture: does a caller's own GH_DEBUG / DEBUG reach them as gh would print it?
# Runs each case directly and through ghcap under each caller debug setting and compares
# stderr after masking per-run values (timestamps, durations, Date, request ids and
# rate-limit counters). Run from a checkout whose origin is a GitHub repository (the
# `pr-view-local` case resolves its repository from the git remote).
#   spike/gh-capture/debug-passthrough.sh <out-dir>
set -uo pipefail
here=$(cd -- "$(dirname -- "$0")" && pwd)
ghcap="$here/../../target/release/ghcap"
out=${1:?usage: debug-passthrough.sh <out-dir>}; mkdir -p "$out"
mask() {
  sed -E -e 's/^(\* Request at ).*/\1T/' -e 's/^(\* Request took ).*/\1D/' \
    -e 's/^(< (Date|X-Github-Request-Id|X-Ratelimit-(Remaining|Used|Reset)): ).*/\1V/' \
    -e 's/"(remaining|used|reset)": [0-9]+/"\1": N/' "$1"
}
declare -A cases=(
  [graphql]="api graphql -f query='query ViewerLogin { viewer { login } }'"
  [not-found]="api repos/nickderobertis/onevcs/nope"
  [pr-view-local]="pr view 771 --json number"
)
printf 'setting\tcase\tdirect_exit\tcaptured_exit\tstderr(masked)\tdirect_stderr_lines\n'
for setting in "GH_DEBUG=1" "GH_DEBUG=true" "GH_DEBUG=api" "GH_DEBUG=0" "DEBUG=1" "DEBUG=api" "DEBUG=1 GH_DEBUG=0"; do
  for id in graphql not-found pr-view-local; do
    tag=$(echo "$setting-$id" | tr ' =' '_-')
    eval "env $setting gh ${cases[$id]}" >/dev/null 2>"$out/$tag.d.err" </dev/null; de=$?
    eval "env $setting \"\$ghcap\" ${cases[$id]}" >/dev/null 2>"$out/$tag.c.err" </dev/null; ce=$?
    r=same; cmp -s <(mask "$out/$tag.d.err") <(mask "$out/$tag.c.err") || r=DIFF
    printf '%s\t%s\t%s\t%s\t%s\t%s\n' "$setting" "$id" "$de" "$ce" "$r" "$(wc -l <"$out/$tag.d.err")"
  done
done
