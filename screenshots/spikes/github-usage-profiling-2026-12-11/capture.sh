#!/usr/bin/env bash
# SPIKE (github-usage-profiling-2026-12-11/spike-visual) — throwaway, never lands.
#
# Re-capture the mock `onevcs usage report`'s four views through the repository's own
# terminal-screenshot machinery: scripts/screenshots-capture.sh drives the release
# binary in its scratch host and normalizes every scene (the four usage scenes
# included), and each usage scene is rendered with the same pinned `freeze` flags and
# vendored font scripts/screenshots.sh uses — to PNG, since that is what a report
# document attaches.
#
# Usage: screenshots/spikes/github-usage-profiling-2026-12-11/capture.sh [out-dir]
#   <out-dir>/usage-report.png         the default report of the last exhausted window
#   <out-dir>/usage-report-by-run.png  the same window by label:onepipeline.run_id
#   <out-dir>/usage-report-by-manager-session.png  the same window by manager session
#   <out-dir>/usage-report-no-calls.png  a window this machine recorded no call in
# out-dir defaults to $ONEPIPELINE_NODE_SCRATCH_DIR/usage-shots.
set -euo pipefail

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../../.." && pwd)"
OUT="${1:-${ONEPIPELINE_NODE_SCRATCH_DIR:?set ONEPIPELINE_NODE_SCRATCH_DIR or pass an out-dir}/usage-shots}"
WORK="$(mktemp -d)"
trap 'rm -rf "$WORK"' EXIT

bash "$REPO_ROOT/scripts/screenshots-capture.sh" "$WORK/capture"

mkdir -p "$OUT"
for scene in usage-report usage-report-by-run usage-report-by-manager-session usage-report-no-calls; do
  freeze "$WORK/capture/scenes/$scene.txt" \
    --language ansi \
    --font.file "$REPO_ROOT/screenshots/fonts/JetBrainsMono-Regular.ttf" \
    --font.family "JetBrains Mono" \
    --font.size 14 \
    --window \
    --background "#0d1117" \
    --padding "20,30" \
    --margin 0 \
    --border.radius 8 \
    --width 868 \
    --wrap 96 \
    -o "$OUT/$scene.png" </dev/null >&2
  echo "$OUT/$scene.png"
done
