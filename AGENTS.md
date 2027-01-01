# AGENTS.md

Durable instructions for humans and agents working in this repo. Write for a
future maintainer, not as a session log. Deterministic steps live in `scripts/`
and the `justfile`; this file holds the judgment.

> `CLAUDE.md` is a symlink to this file — edit `AGENTS.md` only.

## What this repo is

`onevcs` is a Rust library + CLI that abstracts version control and its remote
host behind two traits (`Vcs`, `RemoteHost`) plus a rules system, so agent
workflows can open, verify, and publish a change without knowing whether the
host is GitHub or GitLab. Host-neutral vocabulary: the review unit is a **change
request**, which GitHub maps to a pull request.

It is consumed as the `onevcs` crate, as the `onevcs` binary (crates.io, PyPI
`onevcs-cli`, npm `onevcs-cli`), and by `onepipeline`.

`crates/onevcs-testing` is the second published crate: in-memory and file-backed
implementations of those two traits, which a consumer puts in `dev-dependencies`
to drive a real `onevcs` without a real GitHub. A separate crate rather than a
feature, because Cargo features are additive across a dependency graph and a
feature could switch test implementations on inside somebody's release binary.

`crates/onevcs-usage` is the third: the record every tool of the stack writes for a
GitHub request, and its local store. It depends on no onevcs crate, so a tool can
record its calls without taking `onevcs`, and it is published first.

`crates/onevcs-usage-report` is the fourth: the report behind `onevcs usage report`, an Nx
project of its own so its journeys run without the rest of the CLI's.

`actions/github-usage` is the GitHub Action that keeps a CI job's GitHub calls with that
job. It is consumed by repository and ref, so a tag of this repository is its release.

## The contract comes first, and it is not negotiable in passing

[`docs/contract.md`](docs/contract.md) is the approved contract, committed
verbatim. It is the source of truth for every public type, trait, config schema,
CLI argument, and event kind in this crate.

The contract is **implemented**, behind private modules that the public surface
does not name. Two rules follow, and they are not conditional on that:

- **Do not add a public item the contract does not name.** Where the contract
  under-specifies a type, the inferred shape and the open questions it leaves are
  recorded in [`docs/inferred-surface.md`](docs/inferred-surface.md) — extend that
  record rather than inventing silently. [`DESIGN.md`](DESIGN.md) holds the design
  decisions that came from the user.
- **Do not resolve a contract conflict by changing the interface.** Report it.

`Error::NotImplemented` (exit code `70`) is what a seam with no body answers.
Publishing a change request for a hosted origin that is not GitHub reaches one:
the identity is well-formed and the policy is honourable, and this build simply
has no implementation for that host. Supplying a `Hosting` does not change that —
the slug is derived from a `github.com/...` identity *before* the factory is
asked, so a second host's vocabulary is still a question nobody has answered.

## Two standing goals on every task

The user drives product features and their request is the priority — but carry
two goals into *every* task. When either is the lowest-error path to what the
user asked, fold it into the same task; otherwise surface it as a follow-up.

1. **Engineer the context for next time.** Realistic end-to-end tests for what
   the user sees (especially a bug the suite missed), scripts that automate
   repeated steps and shrink their output to signal, and terse notes here for
   what the code doesn't show.
2. **Engineer the codebase and environment.** Keep `just bootstrap` working from
   a clean clone and local/CI parity exact (same recipes, same pinned
   toolchain), so results are repeatable rather than "works on my machine."

## Stack and composition

<!-- llmlint: ignore-block[agents_md_durable_and_terse] this section is a required
artifact, not free-form prose: create-repo's check_repo_baseline.py verifies it is
present and filled in, and it is the one record of why the tooling is what it is —
which a future task cannot recover from the tree. Kept to the decision and its
rationale; the mechanics live in the files named. -->

- **Product shape:** cli (a Rust library with a thin binary on top).
- **Language(s):** rust, plus bash for the wrappers and Node for the npm assembler.
- **References composed:** `base`, `shapes/cli`, `languages/rust`,
  `intersections/rust-cli`, `ci`, `llmlint`, `releasing`, `project-graph`.
- **Excluded, and why:** **asdf / direnv** — `rust-toolchain.toml` and the
  committed lockfiles already pin everything. **`languages/bash`** — the shell
  under `scripts/` and `crates/onevcs/release/` is CI and release wiring, not a deliverable, and its decisions
  are gated by the Rust journeys that drive each script the way its caller does
  (the `onevcs-scripts-e2e`, `onevcs-graph` and `onevcs-coverage-script` tiers) rather than by bats and kcov. **A curl-pipe installer and a
  composite action** — all three documented install surfaces are registries, so
  nothing constructs a release asset's name and no asset-naming contract can
  drift. **Separate Nx projects for the wheel and the npm package** — both carry
  the same prebuilt binary and are assembled at release time, so they are
  packaging of the one deliverable rather than deliverables of their own.
<!-- llmlint: ignore-end[agents_md_durable_and_terse] the required-artifact scope ends here.
-->

## Command surface

`just --list` is the index; do not hand-roll equivalents. What it does
not tell you:

- **`just gate` is the bar, not `just check`.** `check` is the deterministic tier
  and stays offline and credential-free; `gate` adds the diff-scoped llmlint tier,
  and that is what must be green before pushing.
- **`just smoke-real` is the one tier neither of them runs.** It is real `git`
  against a real GitHub remote and the real API through the real `gh`, over the
  scratch repository the `ONEVCS_SMOKE_REPO` key names, and it lives in its own test
  binary (`crates/onevcs/tests/smoke/`) so the offline tiers' filters exclude it by
  name. It runs as the uncached `onevcs-live:smoke-real` target, from a workflow of
  its own (`smoke.yml`). It needs `gh` and a credential and refuses loudly without
  one; it never skips.
- **The repo-wide verbs delegate to Nx** (`scripts/nx.sh`), which fans the uniform
  target names across the graph. A target's *body* belongs to its project, never
  to a for-each loop here. The `onevcs` project's `format-check`, `lint` and `doc`
  run `--workspace`, so they cover every other crate too — which is
  why `crateSource` in `nx.json` names `crates/**/*` rather than only that project's
  own root. A second Nx project for the wheel or the npm package would run the same
  `--workspace` commands twice.
- **Tests are split into Nx projects by what they read, not by crate.**
  Expensive decoding, cancellation and export telemetry keep their own precise
  cache inputs so unrelated changes do not rerun them. Moving a journey to its own
  edge changes cache ownership, never the normal check or coverage bar: keep both
  complete. Script and workflow changes reach the scripts and contract tiers
  rather than the crate's unit tier.
- **`onevcs-history-workload` times the release build over a generated history**, so its
  `test` measures first and alone and runs its journeys after. One of them runs the published
  onevcs 0.78.1, which `just bootstrap` fetches (`scripts/ensure-released-onevcs.sh`).
- **Coverage is enforced once, at 95%, over the union of the instrumented tiers**
  (`onevcs:coverage`), never by one tier alone.
- **`just lint-llm-diff` is plain llmlint under Nx's own cache.** The cached
  `workspace:lint-llm-diff` target runs `llmlint --diff` against the base the recipe
  resolves to a commit, keyed on the tracked tree, `LLMLINT_DIFF_BASE_SHA` and
  `llmlint fingerprint`, so a pass replays only for the same tree, base and judge,
  and a failure is never cached; `--skip-nx-cache` after the base re-judges. The
  recipe runs Nx with `NX_RUN_COMMANDS_DIRECTLY=false`, because Nx otherwise loses a
  fast-failing task's output when its stdout is not a terminal, and Nx stays on
  23.1.x at or after 23.1.2 (an earlier one truncates a piped replay, a later one
  prints nothing inline to an AI agent). `just lint-llm-diff-journeys` holds all of
  it to the real Nx and the installed llmlint.
- **`just screenshots` is informational and lives outside both**, like `deps-check`,
  `semver-check` and `smoke-real`. It drives the real release binary against a scratch
  host built the way the e2e tier builds one and renders each scene to a deterministic
  SVG whose digest is committed; `.github/workflows/visual-docs.yml` is its own
  workflow and no step of it is reachable from `check`, from `gate`, or from CI's
  `gate` job.
- **Bootstrap installs no Git hooks.** CI owns verification, including screenshot
  comparison. Existing clones may still point `core.hooksPath` at `.githooks`;
  leave that setting alone so clone-owned hooks remain active. Manual `just gate`
  and screenshot capture, baseline and review commands remain available.
- **Affected selection fails closed** (`scripts/nx-affected.sh`): with no
  derivable base it runs everything, because a speed optimisation that can
  silently skip a check is a correctness hole. The base is `ONEVCS_NX_BASE_SHA`
  when a caller names one (a push build passes the commit the push replaced), else
  the merge base with `ONEVCS_NX_BASE_REF`/`GITHUB_BASE_REF`; a named commit this
  checkout does not have fails closed rather than falling back to a branch.

## Commits, releases, and merging

- **Squash-merge only, via PR, with auto-merge.** `main` is protected: merge
  commits and rebase-merging are off, so one PR is one squash commit whose
  subject is the PR title. Queue with `gh pr merge --auto --squash`; head
  branches auto-delete. Admins may bypass in a break-glass.
- **All gating checks are required**: `gate`, `cross`, `msrv`, `deny`, `install`,
  `pr-title`, and `llmlint`. `published-smoke.yml` runs on `release.yml`
  completing and on manual dispatch, never on a pull request, so it cannot be
  required — branch protection lists contexts a pull request reports. Its own
  `report` job is what a failure of it announces itself through, since no PR turns
  red for it: `scripts/report-workflow-failure.sh` opens one issue here and
  comments on that same issue at each further failure. `smoke` is deliberately not on that list: it
  runs from its own workflow, `smoke.yml`, on `pull_request` only, and takes
  `secrets.RELEASE_PLZ_TOKEN` as `GH_TOKEN`, failing before it builds anything, naming that
  secret, when it is absent — and that token is not allowed to read the scratch
  repository's checks, so one of its journeys cannot pass, and requiring it would
  block every pull request on a permission only the operator can grant. Make it
  required once that permission exists and a run is green. Nor are `sweep` (below),
  `budget-results` and `notignored.yml`'s suppressions comment, and no required job
  `needs` any of them.
- **A budget's result is kept as well as judged.** Every budgets check saves its report
  under `budget-reports/`, the job running it uploads that whatever the verdict, and
  `budget-results` only collects: in `ci.yml` for a pull request, and in a workflow of
  its own for a push to `main`, because `ci.yml` cancels a push's run. A new budgets
  file, budget or job that measures one goes in the list in
  `.github/tests/policy.test.mjs`, with its report and jobs or why CI does not measure
  it.
- **PRs follow `.github/pull_request_template.md`** — terse **What** and **Why**;
  it becomes the squash body. `.github/CODEOWNERS` routes the review by subtree,
  so a packaging or workflow change is not reviewed as if it were a crate change.
- **Releases are fully automated; the only human action is merging a PR.**
  release-plz is the single version driver: it computes the version from
  conventional commits, opens a release PR, and on merge tags `vX.Y.Z` and cuts
  the GitHub Release, which triggers `release.yml` to build and publish. Nobody
  hand-edits a version, hand-tags, or hand-dispatches a publish. Pre-1.0 bump
  policy: `feat` → minor, `fix`/`perf`/`refactor`/`build` → patch, `!` or
  `BREAKING CHANGE` → minor; `chore`/`docs`/`ci`/`test`/`style` do not release.
  At 1.0 the usual semver regime takes over (`!` → major).
- **Releases batch, so the full sweep runs on the release PR and nowhere else.**
  release-plz accumulates every merge to `main` behind one release PR, so the
  commit that ships is that PR's and no merge job swept it. Every pull request and
  every push to `main` therefore runs the affected tier in `gate` — a pull request
  against its merge base, a push against the commit it replaced
  (`github.event.before`) — and only release-plz's release PR (a `release-plz-*`
  head branch) also gets one `run-many` sweep of every project's `check`, in CI's
  `sweep` job. `scripts/ci-tier.sh` is the one place that decides which;
  `tests/e2e/graph.rs` drives it over both kinds of pull request.
- **`release.yml`'s `test` job re-gates what a Release tags, on purpose.** A
  release-plz Release tags the merge of a release PR the sweep already covered, but
  a Release cut by hand is the supported fallback, it can tag any commit, and this
  job is the only gate that commit passes before publishing to registries that
  cannot take a version back. Keep it.
- **The commit type is not the only thing that decides a bump.** `semver_check` is
  on, so release-plz runs cargo-semver-checks against the last released version and
  a surface break bumps whatever the type said. Keep cargo-semver-checks installed
  in `release-plz.yml`: a job that has release-plz without it falls back to the
  commit type and says nothing. `just semver-check` asks the same question before
  you push, from the registry's baseline rather than the branch's.
- **What releases is what the crate packages, so the release tooling lives in
  it.** release-plz walks only commits that touch `crates/onevcs/` and counts one
  only where it changed a file `cargo package --list -p onevcs` names. The scripts
  `release.yml` runs to build, package and verify what it publishes are therefore
  under `crates/onevcs/release/` and in the crate's `include`, so a `fix:` to one
  ships; a script in the root `scripts/` never could, which is how a fix to the npm
  build once merged and released nothing. A new script on the release path goes
  there. CI-only scripts, the workflows, the docs and the tests stay out, so a
  change that publishes nothing releases nothing — and so does the root
  `justfile`, which Cargo cannot package: its `release-packaging` recipe is a
  one-line delegation, so keep the logic in the script. `crates/onevcs/Cargo.lock`
  is a symlink to the workspace lock for release-plz's sake (`release-plz.toml`
  says why): without it every commit under `crates/onevcs/`, tests included,
  released.
- **One version source.** `crates/onevcs/Cargo.toml` is it, for the CLI and
  everything packaged from it: the wheel takes it via maturin's
  `dynamic = ["version"]` and the npm packages via `crates/onevcs/release/npm-build.mjs`.
  Never write a version into `pyproject.toml` or `npm/onevcs/package.json`.
- **A lockfile outside the workspace is the release job's to carry.** `compat/`
  links `crates/onevcs` by path, so its `Cargo.lock` records the version a release
  bumps, and release-plz refreshes only the workspace's lock. The `release-plz` job
  therefore runs `scripts/release-pr-carry.sh`, which runs
  `scripts/release-pr-lockfiles.sh` on the release PR's branch and pushes what it
  changes; release-plz has no hook in between. `just
  release-pr-check` (CI's `release-pr` job) cuts a release PR's tree offline with
  `release-plz update` and runs the `--locked` bootstrap on it — a new path
  dependency from outside the workspace belongs in that script. On the release PR
  itself the tree is already cut, so the check bootstraps it as it stands and then
  cuts the release after it, with that tree as the baseline; it tells the two apart
  by release-plz's own rule (a version that differs from the baseline tag's is a
  bump already made). `just release-pr-journeys` holds both to the real pinned
  `release-plz`, and like `smoke` it is its own test binary outside `check` and
  `gate`, run by that same CI job.
- **`onevcs-testing`, `onevcs-usage` and `onevcs-usage-report` version and tag on their own.** Each is its
  own deliverable, so a change to a test provider must not bump the CLI everyone
  installs. Each tag is `<crate>-vX.Y.Z` (one `git_tag_name` template for several
  packages would collide) and none cuts a GitHub Release (a Release is what
  triggers `release.yml` to build the binaries, wheels, and npm packages — none of
  which they have). All four crates are published by the one `publish-crate` job, in
  dependency order, so a bump of any reaches crates.io with the next `onevcs` Release.
- **A packaging input is a path, and the gate checks it resolves.** The release
  archive's `include` and the npm launcher's `files`/`bin` are copied from the
  checkout root and the package directory respectively, and a path that is not
  there fails *after* a green compile, on a release nobody re-runs. That is how
  v0.1.0 and v0.1.1 shipped no binaries and no npm package while crates.io and
  PyPI looked healthy. `tests/contract.rs` parses those paths out of the
  workflow and the manifest and asserts each one exists — so add a file to
  `include` freely, but add the file too. It is also why the changelog lives at
  the repository root (`changelog_path` in `release-plz.toml`) rather than beside
  the crate: that is where the archive step looks, and where the sibling repos
  keep theirs.
- **What this repository publishes is declared in `release-targets.toml`, and
  answered by `scripts/release-probe.sh`.** A consumer sequences its own work
  behind a release of ours, and it can only do that for a target it can name and
  probe. The document is the canonical release-target schema in
  [`docs/contract.md`](docs/contract.md), which six repositories write against, so
  a host-side reader parses one shape rather than one per repository — `onevcs
  release declaration .` reads it through the same reader a consumer uses. Four
  rules hold it together. The identifier is registry-qualified — `crate:`, `pypi:`,
  `npm:` — because `onevcs-cli` is *both* a PyPI project and an npm package
  published from here on two cadences, so the bare name is two artifacts. The probe
  takes one identifier and answers exactly three ways: exit 0 with a version, exit 0
  with nothing (no release yet), or non-zero with its reason (**not answered**) —
  and the last two never collapse, because a consumer holds indefinitely on one and
  acts on the other. It is spawned as a direct subprocess with only `PATH` and
  `HOME` and no credential, so it reads public registries and nothing else, and an
  identifier it does not recognise is *not answered* rather than empty — a `covers`
  entry included, because that is what makes something covered not a wait. And the
  four per-platform npm packages are not targets: they exist only for the launcher
  to resolve at its own exact version, so `npm:onevcs-cli` is the whole wait and
  they are its `covers` list. `tests/contract.rs` derives what this repository
  publishes from the release workflow and the manifests and holds the declaration to
  it in both directions, so a new artifact fails the gate rather than going
  undeclared; `tests/e2e/declaration.rs` holds the document itself to the schema,
  through the compiled binary.

  **The probe reads that document leniently, and deliberately.** It has no TOML
  parser — it is bash with `curl` and `grep` — so it takes the `id` of each
  `[[target]]` and nothing else, which is what keeps a `covers` or a `[[retired]]`
  identifier out of its answers. What the document *is* — every required field,
  every short name — is the crate reader's question, asked by the gate. Do not grow
  a second schema check in shell.

`gh-secrets.json` names the secrets a fork or a fresh clone must provision;
values live in the secret store, never in the tree. One GitHub resource outside
this repository belongs to it: the scratch repository the `smoke` job publishes to
and the only one it is allowed to touch. Its identity is itself one of those
secrets, `ONEVCS_SMOKE_REPO`, so the tree never names it.

## Invariants (non-negotiable)

- The gate is strict. No warnings-only mode: a diagnostic is an error, or it is
  suppressed at its site with a written reason.
- **Coverage is enforced at 95% line coverage.** Lower it only with a documented
  reason here.
- **Tests are realistic, not mocked**, and complete rather than minimal: drive
  the real binary the way a user does, over every journey, happy path *and*
  failure. Coverage is the floor, never the target.
- Validate external input at its trust boundary, and reject it with a message
  naming the problem.
- Security is gate-level: no secrets in the tree, least-privilege CI tokens, and
  a narrow agent allowlist in `.claude/settings.json`.
- **`70` is this repo's own exit code**, and the only one the contract does not
  fix: the command parsed but the seam behind it is not implemented. A hosted
  origin that is not GitHub answers it today; anything else that reaches it is a
  seam that arrived without a body.

## Scripts and output are context

Quiet on success — a line or nothing. On failure, print the exact error and a
concrete next action. `scripts/nx.sh` preserves each run's full output at
`.logs/<label>.log` (gitignored, owner-only, credential values redacted) so a
green run owes one line and a red one still has everything.

## Keeping the allowlist current

`.claude/settings.json` holds the agent command allowlist and the tool enforces
it. Keep it current: when a command becomes part of the routine workflow, add it
there instead of re-approving it every session. Keep it narrow.
