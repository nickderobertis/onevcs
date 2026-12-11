#!/usr/bin/env bash
# spike-gh-capture: what one release-plz run's own TRACE log (RELEASE_PLZ_LOG=trace, from
# release-plz-probe.sh) recovers about its GitHub requests. Per run: requests (HTTP/2
# HEADERS frames sent), responses (HEADERS frames received), connections and their hosts,
# and how many log lines name a request's URL or status — the fields a record would need.
#   spike/gh-capture/release-plz-count.sh <probe-out-dir>
set -uo pipefail
d=${1:?usage: release-plz-count.sh <probe-out-dir>}
printf 'run\texit\tstdout_lines\tstderr_lines\trequests_sent\tresponses_received\tconnections\thosts\tlines_naming_a_url\tlines_naming_a_status\n'
for run in release-pr release; do
  e="$d/$run.err"
  hosts=$(grep -o "starting new connection 'Some(\"[^\"]*\")'" "$e" | sed -E 's/.*"(.*)".*/\1/' | sort -u | paste -sd, -)
  printf '%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\n' "$run" "$(cat "$d/$run.exit")" "$(wc -l <"$d/$run.out")" "$(wc -l <"$e")" \
    "$(grep -c 'DEBUG send frame=Headers' "$e")" "$(grep -c 'DEBUG received frame=Headers' "$e")" \
    "$(grep -c 'starting new connection' "$e")" "${hosts:--}" \
    "$(grep -cE 'https://api\.github\.com/' "$e")" "$(grep -ciE 'status: [0-9]{3}|status=[0-9]{3}' "$e")"
done
