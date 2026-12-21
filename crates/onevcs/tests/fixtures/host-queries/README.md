# Recorded GitHub responses for `onevcs host`

`tests/e2e/host_queries.rs` replays these through `ONEVCS_GH`. Nothing here is
hand-written: every file under `recordings/` is a real GitHub REST response.

## Format

Each recording is one JSON envelope, `{"request": {"method", "url"}, "status",
"headers", "body"}`, with `body` the parsed response and `headers` limited to
`content-type`, `date`, `etag`, `last-modified`, `link` and the `x-github-api-version-selected`
and `x-ratelimit-*` headers. Nothing that carries a credential was kept.

The replay serves a recording's status, its headers (canonically capitalised, `Link`
included) and its body, re-serialised without whitespace in its recorded key order, the way
`gh api --include` prints a response.

## Where each set came from

- `onepipeline-*` directories — recorded by the `spike-actions-telemetry` spike from the
  public `nickderobertis/onepipeline` repository: one CI run, a run re-run to attempt 3, the
  v0.72.0 release with its pull requests' runs and jobs, and a 71-job listing at 30 a page.
  Only the recordings a journey reads were copied.
- `recorded-for-host-queries/` — recorded for this suite, read-only, with `gh api --include
  --method GET`: onepipeline's closed-pull-request page carrying v0.72.0's three pull
  requests (and the same listing at seventeen a page, whose first page ends after v0.71.1's
  commit), its releases listing at five a page (so the previous release is on page 2), an
  empty `pull_request` listing at the release commit, the jobs of the Visual docs run #914's
  head ran again just after its merge, the same closed pull requests at five a page and
  #914's head's runs at two a page (so each listing is followed through its `Link`s), the
  empty comparison of v0.72.0 with itself, and GitHub's 404 and 401 answers;
  `skilltest`'s v0.13.0 range, whose last commit was pushed with no pull request, its
  closed pull requests whole and at twelve a page (whose first page ends on one updated
  before v0.12.2's commit), and that tag, which is lightweight, with the runs at its
  commit; `onejudge`'s releases, whose tags moved from `v` to `onejudge-v`; `k3s-io/k3s`'s `v1.28.3+k3s2`, a tag whose name needs
  percent-encoding, with the empty runs listing at its commit; `torvalds/linux`'s
  `v2.6.11-tree`, an annotated tag of a tree; onepipeline's `v0.72.0...v0.73.0` at one
  commit a page; a `ziglang/zig` run whose jobs waited for self-hosted runners labelled
  `self-hosted`, `Linux`, `riscv64`; a `MinecraftJack64/Karel-Survival` run whose jobs asked
  for `ubuntu-latest` and `windows-latest` at once, and were cancelled with no runner; and a
  `nick-derobertis-site` pull request head whose Visual docs run failed to start, the only
  run with an empty job listing in the public repositories surveyed.

- `recorded-for-the-stand-in/` — recorded on 2026-12-20, read-only, with `gh api --include
  --method GET`, as the shapes `host_queries/stand_in.rs` writes its journeys' values over:
  one `budget-results` artifact of the public `nickderobertis/onepipeline-ui` (`per_page=1`),
  one commit of `nickderobertis/onevcs`'s `main` (`per_page=1`), and the pull request
  GitHub associates with that commit. The stand-in serves no recording as it came; it
  refuses to write any field a recording does not carry.

## Scrubbing

Every e-mail address in `recorded-for-the-stand-in/` other than GitHub's `noreply` was
replaced by `author@example.invalid`, in the commit's author and in the signed payload
that repeats it.


The public boundary refused one name in a few recordings: a private organisation's domain,
in commit authors' e-mail addresses and commit messages. It was replaced by `example`,
in the text of the file and nowhere else. No field an answer reports carries it, and the
spike's `hand_check.sh` reaches the same selections from the scrubbed files as from the
originals. `onevcs boundary check --destination public` passes every file here.

## Scenarios

`scenarios/*.json` say what one replay serves: each entry names a recording, served for the
request it recorded unless `for` names another, and `keep_runs` leaves every other run out
of a runs listing (with `total_count` set to match). Those two are the only ways a replay
departs from what GitHub answered to the request asked, and every entry using either says
`why`.
