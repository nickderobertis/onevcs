#!/usr/bin/env bash
# spike-gh-capture: what does release-plz's own logging say about each GitHub request it
# makes, and how many does one `release-pr` and one `release` make?
#
#   RP_REPO=<owner/name of a throwaway repository> spike/gh-capture/release-plz-probe.sh <out-dir>
#
# On RP_REPO it pushes a throwaway base branch holding a minimal crate (release-plz.toml:
# git_only, publish = false, so nothing reaches a registry) with tag `<branch>-v0.1.0` and
# a `feat:` commit after it, then runs, with RELEASE_PLZ_LOG=${RP_LOG:-trace}:
#   1. `release-plz release-pr` on the base branch (opens a release pull request);
#   2. `release-plz release` on that pull request's head (tags `<branch>-v0.2.0` and creates
#      its GitHub release).
# Each run's stdout and stderr are kept apart (<out>/{release-pr,release}.{out,err}), with
# `GET /rate_limit` (uncharged) read before and after each. Finally it removes everything it
# created: closes the pull request, deletes its branch, both tags, the GitHub release and
# the base branch, and lists what it removed. The token is gh's, passed by environment and
# never printed; the logs are checked for it.
set -euo pipefail
out=${1:?usage: release-plz-probe.sh <out-dir>}; mkdir -p "$out"; out=$(cd "$out" && pwd)
repo=${RP_REPO:?set RP_REPO=<owner/name>}
level=${RP_LOG:-trace}
stamp=$(date -u +%Y%m%d%H%M%S)
base="spike-release-plz-probe-$stamp"
url="https://github.com/$repo.git"
work=$(mktemp -d); trap 'rm -rf "$work"' EXIT
G=(git -C "$work/probe" -c user.name=spike -c user.email=spike@example.invalid -c commit.gpgsign=false)

rl() { gh api rate_limit --jq "[\"$1\", (now|floor), .resources.core.used, .resources.graphql.used, .resources.core.reset, .resources.graphql.reset] | @tsv"; }
printf 'phase\tunix\tcore_used\tgraphql_used\tcore_reset\tgraphql_reset\n' >"$out/rate-limit.tsv"

mkdir -p "$work/probe/src"
cat >"$work/probe/Cargo.toml" <<EOF
[package]
name = "spike-release-plz-probe"
version = "0.1.0"
edition = "2021"
description = "Throwaway crate for spike-gh-capture; never published"
license = "MIT"
repository = "https://github.com/$repo"

[workspace]
EOF
cat >"$work/probe/release-plz.toml" <<EOF
[workspace]
git_only = true
publish = false
changelog_update = true
git_tag_name = "$base-v{{ version }}"
git_release_name = "$base-v{{ version }}"
EOF
echo 'pub fn probe() {}' >"$work/probe/src/lib.rs"
"${G[@]}" init -q -b "$base"
"${G[@]}" add -A; "${G[@]}" commit -qm "feat: spike-gh-capture release-plz probe (throwaway)"
(cd "$work/probe" && cargo generate-lockfile -q); "${G[@]}" add -A; "${G[@]}" commit -qm "chore: lockfile"
"${G[@]}" tag "$base-v0.1.0"
echo 'pub fn probe_two() {}' >>"$work/probe/src/lib.rs"
"${G[@]}" commit -qam "feat: a second function"
"${G[@]}" remote add origin "$url"
"${G[@]}" push -q origin "$base" "refs/tags/$base-v0.1.0" 2>/dev/null
"${G[@]}" branch -q --set-upstream-to "origin/$base" 2>/dev/null || "${G[@]}" fetch -q origin

export GITHUB_TOKEN; GITHUB_TOKEN=$(gh auth token)
run() { # name args...
  local name=$1; shift
  rl "before-$name" >>"$out/rate-limit.tsv"
  set +e
  (cd "$work/probe" && RELEASE_PLZ_LOG=$level NO_COLOR=1 release-plz "$@" --git-token "$GITHUB_TOKEN" --output json \
    >"$out/$name.out" 2>"$out/$name.err")
  echo $? >"$out/$name.exit"
  set -e
  rl "after-$name" >>"$out/rate-limit.tsv"
}
run release-pr release-pr
pr=$(gh pr list -R "$repo" --base "$base" --json number,headRefName --jq '.[0] | "\(.number) \(.headRefName)"')
pr_number=${pr%% *}; pr_head=${pr#* }
"${G[@]}" fetch -q origin "$pr_head"; "${G[@]}" checkout -q -B "$pr_head" FETCH_HEAD
"${G[@]}" branch -q --set-upstream-to "origin/$pr_head" 2>/dev/null || true
run release release

for f in release-pr release; do
  if grep -qF -- "$GITHUB_TOKEN" "$out/$f.err" "$out/$f.out"; then echo "TOKEN FOUND in $f output" >&2; fi
done
unset GITHUB_TOKEN

# Remove everything the probe created, and say what it was.
{
  echo "created: base branch $base, tag $base-v0.1.0 (pushed by this script)"
  echo "created by release-pr: pull request #$pr_number (head $pr_head)"
  gh release list -R "$repo" --json tagName --jq ".[] | select(.tagName | startswith(\"$base\")) | \"created by release: release \(.tagName)\""
  gh pr close "$pr_number" -R "$repo" --delete-branch >/dev/null 2>&1 && echo "removed: closed #$pr_number, deleted $pr_head"
  for t in $(gh release list -R "$repo" --json tagName --jq ".[] | select(.tagName | startswith(\"$base\")) | .tagName"); do
    gh release delete "$t" -R "$repo" --yes --cleanup-tag && echo "removed: release and tag $t"
  done
  for t in $(git ls-remote --tags "$url" "refs/tags/$base-*" | awk '{print $2}'); do
    git -C "$work/probe" push -q origin --delete "$t" 2>/dev/null && echo "removed: tag ${t#refs/tags/}"
  done
  for b in $(git ls-remote --heads "$url" | awk '{print $2}' | grep -E "$base|release-plz-" || true); do
    git -C "$work/probe" push -q origin --delete "$b" 2>/dev/null && echo "removed: branch ${b#refs/heads/}"
  done
  echo "left on $repo: $(git ls-remote "$url" | grep -c -E "$base|release-plz-" || true) refs from this probe"
} | tee "$out/cleanup.txt"
spike/gh-capture/release-plz-count.sh "$out"
