# The GitHub answers the usage-report journeys serve

`artifact.json` is one entry of `GET /repos/{owner}/{repo}/actions/artifacts` as GitHub
answered it on 2026-12-18 for a public repository, its repository and ids replaced.
`tests/e2e/usage_store/host.rs` fills in each artifact's id, name and dates and serves the
pages with the status line, `Link` and rate-limit headers that same answer carried. The
records inside the artifacts, and the local store's, are written by the journeys through
`onevcs_usage::record()`.
