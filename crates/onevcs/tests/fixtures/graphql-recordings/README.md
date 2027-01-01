# Recorded GitHub GraphQL responses for `follow_checks`, `release_holdup`, `allows_auto_merge`, `visibility_by_graphql` and `inspect_repositories`

Nothing here is hand-written. Each `<name>.json` is exactly what `gh api graphql`
printed for GitHub's answer, and `<name>.args` is the argument vector the `onevcs`
binary handed `gh` for it, one argument a line (`printf '%s\n' "$@"`).

## How they were recorded

On 2026-12-03, with the user's own credential, read-only, when the standings query began
reading each rollup through the pull request's own `commits(last: 1)` rather than its
`headRef`. Every recording was made by the real binary, with `ONEVCS_GH` naming a wrapper
that ran the real `gh` and kept each argument vector and answer; each repository was
registered from a scratch checkout whose `origin` names it.

- `printobserver-*` — the public `nickderobertis/printobserver` repository.
  `onevcs release holdup` (a `release_change: {head: "release-plz-*"}` rule) made the
  listing and the one standings read of its open release-plz pull request, #440;
  `onevcs change follow-checks` over the repository's 51 newest pull requests, each at
  its head, made the two standings queries of 50 and 1.
- `printobserver-standings-without-closes` — the holdup's standings query with its
  `closingIssuesReferences` selection taken out: the query a read asks again where a
  credential may not see the issues a change request closes. The wrapper turned the
  first standings query down with the refusal GitHub gives such a credential, so the
  binary built and sent this one, which the real `gh` answered.
- `vscode-standings-rulesets` — `onevcs change follow-checks` of `microsoft/vscode`'s
  #345592 at its head: the standings query with declarations. `printobserver` declares no
  ruleset, and this answer carries rulesets whose rules have `null`, `{}` and
  `requiredStatusChecks` parameters.
- `pydantic-standings-status-context` — the same read of `pydantic/pydantic`'s #14022,
  whose last commit carries a commit status: the one answer here with a `StatusContext`
  node.
- `pydantic-fork-*` — `pydantic/pydantic`'s #14069, opened from a fork. A
  `release_change: {head: "abi3-support"}` rule made `onevcs release holdup` read the
  listing and the standings of that pull request; `onevcs change follow-checks` and
  `onevcs change standings` of it sent that same standings query, byte for byte. Its
  head ref resolves in the fork, where `isRequired(pullRequestNumber:)` is answered
  `NOT_FOUND`; its own last commit is what this query reads, and GitHub marks each
  context required or not for it.
- `printobserver-auto-merge-allowed` — `repository.autoMergeAllowed` of the same public
  repository, recorded on 2026-12-04 with gh 2.96.0 (onevcs#447), by handing the real `gh`
  the argument vector the binary's `allows_auto_merge` sends — taken from the substituted
  host's call log, the repository's owner and name swapped in — because the binary asks
  it only after a publication's check wait elapses, which a read-only recording cannot
  bring about. The same `gh` refused `gh repo view --json autoMergeAllowed` with
  `Unknown JSON field: "autoMergeAllowed"`, which is why the read is GraphQL's.
  `Repository.autoMergeAllowed` is already in `introspection.json` as `Boolean!`.
- `printobserver-visibility` — `repository.visibility` of the same public repository,
  recorded on 2026-12-10 with gh 2.96.0 the way `printobserver-auto-merge-allowed` was:
  the argument vector the binary's `visibility_by_graphql` sends, owner and name swapped
  in, handed to the real `gh`, because the binary asks it only once the REST read of the
  repository went unanswered, which a read-only recording cannot bring about.
- `several-repositories` — the one question `inspect_repositories` asks, with what a merge
  requires, about `cli/cli`, `pydantic/pydantic`, `nickderobertis/onevcs` and a name nobody
  has, recorded on 2027-01-01 by handing the real `gh` the argument vector the library
  sends. It is an answer in part, so `gh` exited 1 having printed it: `data` with the
  missing repository `null` and `errors` naming it. The credential administers only
  `onevcs`; GitHub answers the classic protection of the other two as `null`, with no
  error, though its REST API reports `cli/cli`'s default branch as protected.
- `introspection.json` — GitHub's own introspection of each type those queries select
  (`__type(name:)` with every field's type), one request a type, keyed by type name. It
  is what says which fields GitHub's schema lets be `null`. `PullRequestCommitConnection`
  and `PullRequestCommit` were asked on 2026-12-03 with the query that answers the
  committed `PageInfo` byte for byte; `GitObject`, which only `headRef { target }`
  selected, was dropped. `RepositoryVisibility` was asked on 2026-12-10 for its
  `enumValues`, so a visibility outside them is refused.

`onevcs boundary check --destination public` passes every file here.

## Who reads them

- `tests/e2e/graphql_replay.rs` serves the `printobserver` and `pydantic-fork-*`
  recordings byte for byte, each
  only for the argument vector it was recorded with, so the journeys there fail when
  the queries this build sends stop being the ones GitHub answered.
- `tests/e2e/recorded_shape.rs` holds every answer the substituted host in
  `standings_host.rs` serves to these queries, and the auto-merge answer the `gh`
  stand-in serves (`tests/e2e/armed.rs`), to the recordings' shape: every object
  carries exactly the keys GitHub's answer to the same selection carried, and a value is
  `null` only where `introspection.json` says the field is nullable, and an enum it
  holds answers one of its values. `tests/e2e/boundary.rs` holds the visibility read the
  binary sends to the recorded argument vector, and the stand-in's answers to the
  recording's shape. `tests/e2e/boundary_questions.rs` serves `several-repositories` to
  the question the library sends, held to the recorded argument vector, and holds the
  stand-in's answer to its shape.

## Re-recording

A change to either query changes its text, and the replay then refuses it. Record the
new answer the same way — the real binary through a recording `ONEVCS_GH` against a
public repository — replace the pair, and run the boundary check over it before
committing.
