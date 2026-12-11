#!/usr/bin/env bash
# spike-gh-capture: GraphQL rate-limit readings from response headers against GET /rate_limit.
# Makes <n> one-point GraphQL calls (`query ViewerLogin { viewer { login } }`), each followed by
# an uncharged `GET /rate_limit`, and prints the X-Ratelimit-Used/Reset each response carried
# beside what /rate_limit said, then the distinct (reset) values the headers showed.
#   spike/gh-capture/graphql-counters.sh <n>
set -uo pipefail
n=${1:-10}
printf 'i\theader_used\theader_reset\trate_limit_used\trate_limit_reset\n'
for i in $(seq 1 "$n"); do
  h=$(gh api -i graphql -f query='query ViewerLogin { viewer { login } }' | tr -d '\r' \
      | awk -F': ' 'tolower($1)=="x-ratelimit-used"{u=$2} tolower($1)=="x-ratelimit-reset"{r=$2} END{print u"\t"r}')
  r=$(gh api rate_limit --jq '"\(.resources.graphql.used)\t\(.resources.graphql.reset)"')
  printf '%s\t%s\t%s\n' "$i" "$h" "$r"
done
