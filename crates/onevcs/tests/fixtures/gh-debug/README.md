# What `gh` prints under `GH_DEBUG=api`

Each file is the debug output of one real `gh` 2.96.0 call against github.com, captured on
2026-12-19 with `GH_DEBUG=api gh … 2>file` and without what `gh` says beside it. `gh` masks
the token itself.

| File | Call |
| --- | --- |
| `rest-query.txt` | `gh api 'repos/…/pulls?state=closed&per_page=1&head=…'` |
| `rate-limit.txt` | `gh api rate_limit` |
| `not-found.txt` | `gh api repos/…/nope`, a 404, which carries no rate-limit header |
| `not-found-at-a-terminal.txt` | the same with a terminal for its standard streams, which colours it and asks the terminal for its background first |
| `refused-at-an-exhausted-window.txt` | `gh api 'search/code?q=…'`, the eleventh in a minute that allows ten |
| `unanswered.txt` | `gh api user` through a proxy that refuses the connection |
| `graphql.txt`, `graphql-cost.txt` | `gh api graphql`, without and with `rateLimit { cost }` |
| `pr-checks.txt` | `gh pr checks`: four requests, the second and third at once and out of `gh`'s own cache |
| `command-traces.txt` | `gh pr view 807` in a checkout, which runs `git` first |
| `download.txt` | `gh api …/artifacts/…/zip`: GitHub's redirect, and the storage host it leads to |

Two kinds of change were made to them. What names a person, a repository, an agent or a
signed URL is replaced (`dana`, `acme/alpha`, `storage.invalid`). And each moment is a token a
journey fills in for the time it runs at: `{at}` when a request was sent, `{date}` when GitHub
answered it, `{reset}` its window's reset, and `{date-of-cache}` and `{reset-of-cache}` those of
an answer `gh` had kept. A refusal no capture here holds is one of these with its body replaced,
in the journey that needs it.
