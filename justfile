# Canonical command surface for onevcs.
#
# `just bootstrap` works from a clean clone; `just check` is the deterministic
# quality gate and `just gate` is the complete pre-push bar (`check` plus the
# diff-scoped llmlint tier). Recipes are quiet on success and specific on failure.
#
# The repo-wide verbs delegate to Nx, which fans the uniformly-named target out
# across every project rather than looping over projects by hand. What a target
# *does* stays with its project — the `_crate-*` recipes below are the Rust
# crate's own tools, named by crates/onevcs/project.json, and the per-tier `_*-test`
# and `_compat-*` recipes are the split test tiers' own, named by the project.json
# files under crates/onevcs/tests/ and compat/.

set shell := ["bash", "-eu", "-o", "pipefail", "-c"]

# llmlint: ignore-file[tool_output_is_signal] recipes that hand straight to cargo,
# clippy, rustdoc, or cargo-deny inherit those tools' diagnostics, which already name
# the exact problem and its fix; a wrapper message would bury them. The recipes whose
# failure needs project-level context (_crate-bootstrap, _crate-test, _crate-fmt-check,
# msrv, the lint-llm tier) add one explicitly.

# The MSRV has one source of truth — Cargo.toml's `rust-version` — so `just msrv`
# cannot promise a floor the manifest no longer declares. CI reads the same field.
msrv-version := `sed -n 's/^rust-version *= *"\([^"]*\)".*/\1/p' Cargo.toml`

# Keep the gate's own output to signal: successes are silent, failures are not.
export CARGO_TERM_QUIET := "true"

# The renderer the terminal screenshots are frozen with. Read out of
# scripts/ci-install-freeze.sh — which is what CI's Visual-docs workflow runs — so the
# local install and the CI install have one pin between them rather than two that
# drift. NOT part of the gate or `just bootstrap`: screenshots are informational, like
# the benches. screencomp (the classify/gallery/PR-comment tool) is installed
# separately; see https://github.com/nickderobertis/screencomp.
freeze-version := `sed -n 's/^freeze_version="\([^"]*\)".*/\1/p' scripts/ci-install-freeze.sh`

# List available recipes.
default:
    @just --list

# Every project's `bootstrap` target, so one clean-clone command provisions the
# whole graph. Serialized: the targets share installers, and two of them running
# at once race the same directory.
# Set up the project from a clean clone.
bootstrap:
    @bash scripts/nx.sh run-many -t bootstrap --parallel=1

# The Rust crate's own provisioning (the `onevcs:bootstrap` target). It provisions
# every tier the workspace's tests are split into, which share its toolchain.
_crate-bootstrap:
    @rustup show active-toolchain >/dev/null 2>&1 || rustup toolchain install
    @rustup component add rustfmt clippy llvm-tools >/dev/null \
      || { echo "cannot add toolchain components — install rustup (https://rustup.rs/) and re-run" >&2; exit 1; }
    @just _ensure-tool cargo-nextest
    @just _ensure-tool cargo-llvm-cov
    @just _ensure-onebudgetspec
    @just _ensure-fuse
    @just _ensure-strace
    @just _ensure-released-onevcs
    @cargo fetch --locked --quiet

# The compatibility project's own provisioning (the `onevcs-compat:bootstrap` target).
_compat-bootstrap:
    @cargo fetch --locked --quiet --manifest-path compat/Cargo.toml

# The published onevcs the history workload runs beside this build over one state root.
# Linux is where it is gated, and that journey refuses rather than skipping without it.
_ensure-released-onevcs:
    @[ "$(uname -s)" != "Linux" ] || bash scripts/ensure-released-onevcs.sh 0.78.1

# One sweep journey mounts a filesystem of its own through `fusermount3`; Linux is
# where it is gated. Provisioned here rather than in the workflow, so a clean clone
# and CI set up through the one command, and a host that cannot install it is told
# what to — that journey refuses rather than skipping.
_ensure-fuse:
    @[ "$(uname -s)" = "Linux" ] || exit 0; \
      command -v fusermount3 >/dev/null 2>&1 && exit 0; \
      if command -v apt-get >/dev/null 2>&1 && sudo -n true 2>/dev/null; then \
        sudo apt-get update -qq && sudo apt-get install -y -qq fuse3; \
      else \
        echo "fusermount3 is missing, and one sweep journey mounts a filesystem through it" >&2; \
        echo "ACTION: install it — Debian/Ubuntu 'sudo apt-get install -y fuse3', Fedora 'sudo dnf install fuse3' — then re-run" >&2; \
        exit 1; \
      fi

# One recovery-workload journey traces the sanitise call's processes and network calls
# through `strace`, and one e2e journey counts the processes a session read starts
# (`tests/e2e/gone_directories.rs`); Linux is where they are gated. Provisioned here for the reason
# `_ensure-fuse` is, and a host that cannot install it is told what to — each journey
# refuses rather than skipping.
_ensure-strace:
    @[ "$(uname -s)" = "Linux" ] || exit 0; \
      command -v strace >/dev/null 2>&1 && exit 0; \
      if command -v apt-get >/dev/null 2>&1 && sudo -n true 2>/dev/null; then \
        sudo apt-get update -qq && sudo apt-get install -y -qq strace; \
      else \
        echo "strace is missing, and a recovery-workload and an e2e journey trace processes through it" >&2; \
        echo "ACTION: install it — Debian/Ubuntu 'sudo apt-get install -y strace', Fedora 'sudo dnf install strace' — then re-run" >&2; \
        exit 1; \
      fi

# These are test runners, not rules: their version cannot change the gate's
# verdict, so both here and CI take the latest rather than keeping two pins that
# drift apart.
# Install a cargo dev tool if it is missing. Quiet when already present.
_ensure-tool tool:
    @command -v {{tool}} >/dev/null 2>&1 || cargo install {{tool}} --locked --quiet

# The tiers run in fail-fast order as dependencies, each fanned across every
# project by Nx. The body then runs the per-project `check` aggregate — the same
# target `just check-affected` uses — which replays from the cache in a second and
# is what stops the full sweep and the affected sweep from covering different tiers.
# Deterministic quality gate, every project.
check: fmt-check lint test coverage doc
    @bash scripts/nx.sh run-many -t check
    @echo "check: ok"

# The complete pre-push bar: the deterministic gate plus the LLM-judge tier scoped
# to this branch's diff. `check` stays offline and credential-free; this is the one
# that needs a harness.
# Full pre-push gate: `check` plus the diff-scoped llmlint tier.
gate base="origin/main": check (lint-llm-diff base)
    @echo "gate: ok"

# What PR CI runs: the same gate, scoped to the projects this branch's diff can
# reach. Fails closed — with no derivable merge base it runs everything.
# Deterministic quality gate, affected projects only.
check-affected:
    @bash scripts/nx-affected.sh -t check
    @echo "check-affected: ok"

# The gate as CI's `cross` legs run it, in one recipe so it cannot drift from the
# stages `check` runs: coverage is measured on Linux only, so every offline tier
# runs through its uninstrumented `test-quick` target instead of `test`.
# Format, lint and every offline tier without coverage (the cross-platform gate).
check-quick:
    @bash scripts/nx.sh run-many -t format-check,lint,test-quick
    @echo "check-quick: ok"

# `true` when this branch's diff can reach any Rust project — the crate or one of
# the test tiers split out of it (`tag:lang:rust`) — so CI can skip the
# cross-platform and install matrices on a change that cannot touch one. Fails
# closed.
# Whether any Rust project is affected by this branch.
affected-rust:
    @bash scripts/nx-affected.sh --affects tag:lang:rust

# Releases batch behind release-plz's release PR, so that PR gets the full sweep and
# every other build the affected tier; scripts/ci-tier.sh is the one place that
# says which. CI's `changes` job reads it, and its `sweep` job runs the answer.
# Which gate tier this CI build owes its commit (`select`), or run it (`run -t check`).
ci-tier *args:
    @bash scripts/ci-tier.sh {{args}}

# Escape hatch for Nx itself, e.g. `just nx show projects` or `just nx graph`.
# Run an arbitrary Nx command against this workspace.
nx *ARGS:
    @bash scripts/nx.sh {{ARGS}}

# Verify formatting without modifying files.
fmt-check:
    @bash scripts/nx.sh run-many -t format-check

# Format the codebase in place.
format:
    @bash scripts/nx.sh run-many -t format

# Lint every project with its own linter; any warning is an error.
lint:
    @bash scripts/nx.sh run-many -t lint

# Every project's test suite, each tier instrumented with its report deferred.
test:
    @bash scripts/nx.sh run-many -t test

# The coverage floor, enforced once over every instrumented tier's profile.
coverage:
    @bash scripts/nx.sh run-many -t coverage

# Build every project's docs; warnings are errors.
doc:
    @bash scripts/nx.sh run-many -t doc

# Verify the crate's formatting without modifying files.
_crate-fmt-check:
    @cargo fmt --all -- --check || { echo "formatting drift above — run 'just format'" >&2; exit 1; }

# Format the crate in place.
_crate-format:
    @cargo fmt --all

# Lint the crate with clippy; any warning is an error.
_crate-lint:
    @cargo clippy --workspace --all-targets --locked --quiet -- -D warnings

# The compatibility project is held to the crate's bar: it is a source file in this
# tree, and one nothing formatted or linted is one nobody reads.
# Verify the compatibility project's formatting without modifying files.
_compat-fmt-check:
    @cargo fmt --all --manifest-path compat/Cargo.toml -- --check \
      || { echo "formatting drift above — run 'just format'" >&2; exit 1; }

# Format the compatibility project in place.
_compat-format:
    @cargo fmt --all --manifest-path compat/Cargo.toml

# Lint the compatibility project with clippy; any warning is an error.
_compat-lint:
    @cargo clippy --manifest-path compat/Cargo.toml --all-targets --locked --quiet -- -D warnings

# The exposure audit's command (`crates/onevcs-exposure-audit`), as its own Nx
# project: the same bar as the crate's, scoped to that package.
_audit-bootstrap:
    @cargo fetch --locked --quiet

_audit-format:
    @cargo fmt -p onevcs-exposure-audit

_audit-fmt-check:
    @cargo fmt -p onevcs-exposure-audit -- --check || { echo "formatting drift above — run 'just format'" >&2; exit 1; }

_audit-lint:
    @cargo clippy -p onevcs-exposure-audit --all-targets --locked --quiet -- -D warnings

_audit-test:
    @cargo nextest run -p onevcs-exposure-audit --locked --status-level fail

# The usage report's crate (`crates/onevcs-usage-report`), as its own Nx project: the same
# bar as the crate's, scoped to that package. Its tests are the `usage-report-tier` below.
_usage-report-bootstrap:
    @cargo fetch --locked --quiet

_usage-report-format:
    @cargo fmt -p onevcs-usage-report

_usage-report-fmt-check:
    @cargo fmt -p onevcs-usage-report -- --check || { echo "formatting drift above — run 'just format'" >&2; exit 1; }

_usage-report-lint:
    @cargo clippy -p onevcs-usage-report --all-targets --locked --quiet -- -D warnings

_usage-report-doc:
    @RUSTDOCFLAGS="-D warnings" cargo doc -p onevcs-usage-report --no-deps --locked --quiet

# The offline suite, split into the Nx test tiers that run it. Each is a nextest
# filterset over the workspace's test binaries, so the split moves no test: the
# tiers below select every test but the `smoke` binary's, which needs a GitHub
# credential and a scratch repository and is run by `just smoke-real` alone, and
# the `release_pr` binary's, which needs the pinned `release-plz` and is run by
# `just release-pr-journeys`, and the `lint_llm_diff` binary's, which needs the
# installed llmlint and is run by `just lint-llm-diff-journeys` — and no test twice. Excluded by name rather than by
# `#[ignore]`, so no journey in either is ever a skipped test.
#
# `scripts-suites` are the `e2e` modules whose subject is this repository's own
# scripts, packaging and workflows rather than the crate: they read
# `scripts/`, `npm/` and `.github/`, so they are the tier a change there reaches.
scripts-suites := "test(/^(scripts|packaging|smoke|state_root|pool_maintenance)::/)"
# `onevcs:test` — every crate's unit tests and every test binary not named below
# (`recorded`, `onevcs-testing`'s `journeys`, `onevcs-usage`'s `record`).
unit-tier := "not (binary(e2e) | binary(sessionless) | binary(contract) | binary(smoke) | binary(release_pr) | binary(lint_llm_diff) | binary(recovery-workload) | binary(export-workload) | binary(pool-workload) | binary(usage-workload) | binary(history-workload))"
# The GiB decoding bounds keep their own cache edge, with the same binary and
# source module, so unrelated journeys do not repeat the expensive decoding.
export-bounds-tier := "binary(e2e) & test(/^export::(extraction_depth_and_byte_limits_refuse_even_accepted_content_without_store_writes|the_export_decoding_budget_is_shared_across_files)$/)"
# Held-read real-client cancellation owns its own affected edge.
export-cancellation-tier := "binary(e2e) & test(/^export::(actual_pre_squash_lfs_upload_cancellation_reports_and_tears_down_its_processes|hosted_change_publication_cancels_actual_lfs_upload_before_its_git_push)$/)"

# Host-scale registry reads own their cache edge; the other cost journeys stay in e2e.
recovery-cost-tier := "binary(e2e) & test(/^cost::a_registry_the_size_of_a_busy_host_answers_inside_the_bound_a_hook_has$/)"

# The check-watch journey writes the record `onevcs:budgets` reads, so it owns its edge:
# the budget follows this one journey rather than the whole e2e tier.
check-watch-tier := "binary(e2e) & test(/^check_executions::two_runs_sharing_check_names_are_each_reported_on_their_own_changes_and_logged_once$/)"

# The journeys of a report's CI fetch write the record one of the `onevcs-usage-workload`
# budgets reads, so they own their edge: a change to nothing they test never runs them.
usage-ci-fetch-tier := "binary(e2e) & test(/^usage_store::ci_fetch_/)"

# The journeys of the store's compaction, which no change to how a report groups or prints
# its answer is to run: their own edge, whose inputs are the store, the compaction, what
# records into it and what reads it.
usage-compaction-tier := "binary(e2e) & test(/^usage_store::compaction_/)"

# What this crate's own operations are recorded as: their sessions and publications run most of
# its sources, so they are kept apart from the two tiers beside them, which run few.
usage-operations-tier := "binary(e2e) & test(/^(request_labels|usage::operations)::/)"

# What recording a `gh` does behind the shim: their own edge, as their matrices of calls and
# timed pipes are no unrelated change's to run.
usage-recording-tier := "binary(e2e) & test(/^usage::/) & not (" + usage-operations-tier + ")"

# What `replace-branch` does to an origin: its journeys clone, rewrite and push over and over,
# so they are run for what a replacement reads and for no other command's change.
replace-branch-tier := "binary(e2e) & test(/^replace_branch::/)"

# The usage report's other journeys belong to the report's own project, beside its crate:
# they drive the built `onevcs`, so they stay in its `e2e` binary.
usage-report-tier := "binary(e2e) & test(/^usage_store::/) & not (" + usage-ci-fetch-tier + ") & not (" + usage-compaction-tier + ")"

# The project graph's journeys run the real Nx over copies of this checkout, and what they
# read is its configuration and the scripts that select from it: their own edge.
graph-tier := "binary(e2e) & test(/^graph::/)"

# The journeys over `scripts/coverage.sh` compile and measure a scratch crate, and read
# that script and the toolchain pin alone: their own edge.
coverage-script-tier := "binary(e2e) & test(/^coverage::/)"

# `onevcs-e2e:test` — the binary's remaining journeys.
e2e-tier := "binary(e2e) & not " + scripts-suites + " & not (" + export-bounds-tier + ") & not (" + export-cancellation-tier + ") & not (" + recovery-cost-tier + ") & not (" + check-watch-tier + ") & not (" + usage-report-tier + ") & not (" + usage-ci-fetch-tier + ") & not (" + usage-compaction-tier + ") & not (" + usage-recording-tier + ") & not (" + usage-operations-tier + ") & not (" + replace-branch-tier + ") & not (" + graph-tier + ") & not (" + coverage-script-tier + ")"
# `onevcs-scripts-e2e:test` — the journeys over the scripts and packaging.
scripts-tier := "binary(e2e) & " + scripts-suites
# `onevcs-contract:test` — the contract tests over workflows, manifests and docs.
contract-tier := "binary(contract)"

# 95% line coverage is the gate, measured over all instrumented tiers together by
# `onevcs:coverage`; lower it only with a documented reason in AGENTS.md.
coverage-floor := "95"

# One tier's tests under coverage instrumentation with the report deferred: its
# profile is kept for `_crate-coverage` (see scripts/coverage.sh, which denies compiler
# warnings for every tier). Each tier's
# `test` target names its own recipe below.
_cover tier filter:
    @bash scripts/coverage.sh run {{quote(tier)}} {{quote(filter)}}

# Coverage instrumentation is measured on Linux only, so the cross-platform CI
# legs run each tier through this (its `test-quick` target) instead of `test`.
# One tier's tests without coverage instrumentation.
_quick filter:
    @cargo nextest run --workspace --locked --status-level fail -E {{quote(filter)}}

_unit-test: (_cover "onevcs" unit-tier)
_unit-test-quick: (_quick unit-tier)
_sessionless-test: (_cover "onevcs-sessionless-e2e" "binary(sessionless)")
# The HTTP executable fixture uses Unix shebangs; Windows still builds this tier.
_sessionless-test-quick:
    @RUSTFLAGS="${RUSTFLAGS:+$RUSTFLAGS }-D warnings" cargo nextest run -p onevcs --test sessionless --locked --status-level fail {{recovery-no-tests}}
_e2e-test: (_cover "onevcs-e2e" e2e-tier)
    @node --test crates/onevcs/scripts/boundary-question-requests-budget.test.mjs
_e2e-test-quick: (_quick e2e-tier)
_check-watch-test: (_cover "onevcs-check-watch" check-watch-tier)
    @node --test crates/onevcs/scripts/check-watch-hour-host-requests-budget.test.mjs
# The journey is Unix-only like `world.rs`, so on Windows the tier selects nothing.
_check-watch-test-quick:
    @RUSTFLAGS="${RUSTFLAGS:+$RUSTFLAGS }-D warnings" cargo nextest run --workspace --locked --status-level fail -E {{quote(check-watch-tier)}} {{recovery-no-tests}}
_usage-report-test: (_cover "onevcs-usage-report" usage-report-tier)
# The journeys are Unix-only, so on Windows the tier selects nothing.
_usage-report-test-quick:
    @RUSTFLAGS="${RUSTFLAGS:+$RUSTFLAGS }-D warnings" cargo nextest run --workspace --locked --status-level fail -E {{quote(usage-report-tier)}} {{recovery-no-tests}}
_usage-ci-fetch-test: (_cover "onevcs-usage-ci-fetch" usage-ci-fetch-tier)
# The journeys are Unix-only, so on Windows the tier selects nothing.
_usage-ci-fetch-test-quick:
    @RUSTFLAGS="${RUSTFLAGS:+$RUSTFLAGS }-D warnings" cargo nextest run --workspace --locked --status-level fail -E {{quote(usage-ci-fetch-tier)}} {{recovery-no-tests}}
_usage-compaction-test: (_cover "onevcs-usage-compaction" usage-compaction-tier)
# The journeys are Unix-only, so on Windows the tier selects nothing.
_usage-compaction-test-quick:
    @RUSTFLAGS="${RUSTFLAGS:+$RUSTFLAGS }-D warnings" cargo nextest run --workspace --locked --status-level fail -E {{quote(usage-compaction-tier)}} {{recovery-no-tests}}
_usage-recording-test: (_cover "onevcs-usage-recording" usage-recording-tier)
_usage-recording-test-quick:
    @RUSTFLAGS="${RUSTFLAGS:+$RUSTFLAGS }-D warnings" cargo nextest run --workspace --locked --status-level fail -E {{quote(usage-recording-tier)}}
_usage-operations-test: (_cover "onevcs-usage-operations" usage-operations-tier)
# The journeys are Unix-only, so on Windows the tier selects nothing.
_usage-operations-test-quick:
    @RUSTFLAGS="${RUSTFLAGS:+$RUSTFLAGS }-D warnings" cargo nextest run --workspace --locked --status-level fail -E {{quote(usage-operations-tier)}} {{recovery-no-tests}}
_replace-branch-test: (_cover "onevcs-replace-branch" replace-branch-tier)
# The journeys are Unix-only, so on Windows the tier selects nothing.
_replace-branch-test-quick:
    @RUSTFLAGS="${RUSTFLAGS:+$RUSTFLAGS }-D warnings" cargo nextest run --workspace --locked --status-level fail -E {{quote(replace-branch-tier)}} {{recovery-no-tests}}
_graph-test: (_cover "onevcs-graph" graph-tier)
# The journeys are Unix-only, so on Windows the tier selects nothing.
_graph-test-quick:
    @RUSTFLAGS="${RUSTFLAGS:+$RUSTFLAGS }-D warnings" cargo nextest run --workspace --locked --status-level fail -E {{quote(graph-tier)}} {{recovery-no-tests}}
_coverage-script-test: (_cover "onevcs-coverage-script" coverage-script-tier)
# Coverage is measured on Linux only and so are its journeys: elsewhere the tier selects nothing.
_coverage-script-test-quick:
    @RUSTFLAGS="${RUSTFLAGS:+$RUSTFLAGS }-D warnings" cargo nextest run --workspace --locked --status-level fail -E {{quote(coverage-script-tier)}} {{coverage-script-no-tests}}
_recovery-cost-test: (_cover "onevcs-recovery-cost" recovery-cost-tier)
_recovery-cost-test-quick:
    @RUSTFLAGS="${RUSTFLAGS:+$RUSTFLAGS }-D warnings" cargo nextest run --workspace --locked --status-level fail -E {{quote(recovery-cost-tier)}} {{recovery-no-tests}}

_export-bounds-test: (_cover "onevcs-export-bounds" export-bounds-tier)
_export-bounds-test-quick:
    @RUSTFLAGS="${RUSTFLAGS:+$RUSTFLAGS }-D warnings" cargo nextest run --workspace --locked --status-level fail -E {{quote(export-bounds-tier)}} {{recovery-no-tests}}

_export-cancellation-test: (_cover "onevcs-export-cancellation" export-cancellation-tier)
_export-cancellation-test-quick:
    @RUSTFLAGS="${RUSTFLAGS:+$RUSTFLAGS }-D warnings" cargo nextest run --workspace --locked --status-level fail -E {{quote(export-cancellation-tier)}} {{recovery-no-tests}}


# Full-size recovery measurement owns one fixture build per scale and invocation.
_recovery-test:
    @node scripts/recoverable-invocation.mjs just _recovery-covered

_recovery-covered:
    @RUSTFLAGS="${RUSTFLAGS:+$RUSTFLAGS }-D warnings" cargo build -p onevcs --bin onevcs --example recoverable_latency --release --locked --quiet
    @RUSTFLAGS="${RUSTFLAGS:+$RUSTFLAGS }-D warnings" ONEVCS_RECOVERY_BINARY="$PWD/target/release/onevcs" ONEVCS_RECOVERY_LATENCY="$PWD/target/release/examples/recoverable_latency" just _cover onevcs-recovery 'binary(recovery-workload)'
    @node --test scripts/recoverable-budget.test.mjs scripts/boundary-check-budget.test.mjs crates/onevcs/scripts/draft-early-lift-budget.test.mjs crates/onevcs/scripts/retire-hour-host-requests-budget.test.mjs crates/onevcs/scripts/boundary-sanitize-budget.test.mjs crates/onevcs/scripts/recovery-cleanup-budget.test.mjs

# Regenerate validated current-build telemetry without running unrelated journeys.
recoverable-journeys: recovery-journeys export-journeys

recovery-journeys:
    @node scripts/recoverable-invocation.mjs just _recovery-quick

# Export evidence is deliberately release-profile and outside instrumented recovery.
export-journeys:
    @node scripts/export-invocation.mjs just _export-workload

_export-workload:
    @RUSTFLAGS="${RUSTFLAGS:+$RUSTFLAGS }-D warnings" cargo build -p onevcs --bin onevcs --release --locked --quiet
    @RUSTFLAGS="${RUSTFLAGS:+$RUSTFLAGS }-D warnings" ONEVCS_EXPORT_BINARY="$PWD/target/release/onevcs" cargo nextest run -p onevcs --test export-workload --release --locked --test-threads=1 --status-level fail {{recovery-no-tests}}
    @node --test crates/onevcs/scripts/export-budget.test.mjs

# The workload binaries and export bounds are Unix-only, so on Windows they have no tests and
# nextest's default refusal of an empty run is no finding; elsewhere an empty run
# still fails, because there the journeys exist.
recovery-no-tests := if os_family() == "windows" { "--no-tests=pass" } else { "--no-tests=fail" }

# The same for the journeys only Linux compiles.
coverage-script-no-tests := if os() == "linux" { "--no-tests=fail" } else { "--no-tests=pass" }

_recovery-quick:
    @RUSTFLAGS="${RUSTFLAGS:+$RUSTFLAGS }-D warnings" cargo build -p onevcs --bin onevcs --example recoverable_latency --release --locked --quiet
    @RUSTFLAGS="${RUSTFLAGS:+$RUSTFLAGS }-D warnings" ONEVCS_RECOVERY_BINARY="$PWD/target/release/onevcs" ONEVCS_RECOVERY_LATENCY="$PWD/target/release/examples/recoverable_latency" cargo nextest run -p onevcs --test recovery-workload --locked -E 'binary(recovery-workload)' --status-level fail {{recovery-no-tests}}
    @node --test scripts/recoverable-budget.test.mjs scripts/boundary-check-budget.test.mjs crates/onevcs/scripts/draft-early-lift-budget.test.mjs crates/onevcs/scripts/retire-hour-host-requests-budget.test.mjs crates/onevcs/scripts/boundary-sanitize-budget.test.mjs crates/onevcs/scripts/recovery-cleanup-budget.test.mjs

onebudgetspec-version := "0.3.4"
onebudgetspec-root := justfile_directory() / "target" / "tools" / ("onebudgetspec-" + onebudgetspec-version)

# Provision the released checker; no implicit installation in a budget read.
_ensure-onebudgetspec:
    @[ -x "{{onebudgetspec-root}}/bin/onebudgetspec" ] || [ -x "{{onebudgetspec-root}}/bin/onebudgetspec.exe" ] \
      || cargo install onebudgetspec --locked --quiet --version {{onebudgetspec-version}} --root "{{onebudgetspec-root}}" \
      || { echo "onebudgetspec {{onebudgetspec-version}} could not be installed; run 'just bootstrap', then retry" >&2; exit 1; }

# Read the producing tier's completed telemetry through the released checker. Every check
# saves its report outside `target/`, which CI's cargo cache restores from another run.
budgets:
    @[ -x "{{onebudgetspec-root}}/bin/onebudgetspec" ] || [ -x "{{onebudgetspec-root}}/bin/onebudgetspec.exe" ] \
      || { echo "onebudgetspec {{onebudgetspec-version}} is missing; run 'just bootstrap', then retry" >&2; exit 1; }
    @"{{onebudgetspec-root}}/bin/onebudgetspec" check budgets.yaml crates/onevcs/budgets.yaml --save-results budget-reports/onevcs.json
_scripts-e2e-test: (_cover "onevcs-scripts-e2e" scripts-tier)
_scripts-e2e-test-quick: (_quick scripts-tier)
_contract-test: (_cover "onevcs-contract" contract-tier)
_contract-test-quick: (_quick contract-tier)

# The coverage floor over every instrumented tier's profile, merged into one report.
_crate-coverage:
    @bash scripts/coverage.sh report {{coverage-floor}} onevcs onevcs-e2e onevcs-sessionless-e2e onevcs-recovery-cost onevcs-export-bounds onevcs-export-cancellation onevcs-check-watch onevcs-usage-report onevcs-usage-ci-fetch onevcs-usage-compaction onevcs-usage-recording onevcs-usage-operations onevcs-replace-branch onevcs-scripts-e2e onevcs-graph onevcs-coverage-script onevcs-contract onevcs-recovery

# A build of `onevcs` that actually shipped, reading what this one writes. It is a
# separate cargo project, and `compat/Cargo.toml` says why: two packages named
# `onevcs` in one resolve graph make `--package onevcs` ambiguous, and that spelling
# is on the release path. It builds into this clone's own `target` like everything
# else — `.cargo/config.toml` reaches it there — and the released `onevcs` it pins
# and the workspace's own carry different versions, so cargo keys the two apart.
# The compatibility check: a released `onevcs` reading this build's envelopes.
_compat-test:
    @cargo nextest run --manifest-path compat/Cargo.toml --locked --status-level fail \
      || { echo "a released onevcs no longer reads what this build writes — see compat/tests" >&2; exit 1; }

# Coverage instrumentation is measured on Linux only, so the cross-platform CI
# legs run the same tiers through this instead of `test`.
# The offline suite without coverage instrumentation, every tier.
test-quick:
    @bash scripts/nx.sh run-many -t test-quick

# Outside `check` and `gate` on purpose: those stay offline and credential-free.
# CI's `smoke` job calls this same recipe, so the journeys are defined once — in
# the test binary — rather than reimplemented as workflow steps.
#
# It needs `gh`, a credential (`gh auth login`, or GH_TOKEN), and ONEVCS_SMOKE_REPO
# naming the scratch repository as owner/name — CI maps the secret of that name.
# Without any of them it fails and names what is missing; it never skips, never
# falls back to a fake, and has no default repository. Which names it will accept
# is the tier's own rule, and the tier says so when it refuses one
# (`tests/smoke/scratch.rs`). `--no-capture`, because its whole
# value is the evidence it prints, and `--no-fail-fast` because a run costs minutes
# and a real credential: stopping at the first failure hides how the other journeys
# fared under the same one, which is the question this tier is asked.
#
# It runs as the uncached `onevcs-live:smoke-real` target, streamed rather than
# folded into a summary line, because what it printed is the evidence.
# Drive both interfaces against real git, a real remote, and the real GitHub API.
smoke-real:
    @ONEVCS_NX_SHOW_OUTPUT=1 bash scripts/nx.sh run onevcs-live:smoke-real

# The `onevcs-live:smoke-real` target's body.
_smoke-real:
    @cargo nextest run --workspace --locked -E 'binary(smoke)' --no-capture --no-fail-fast \
      --status-level all

# The tiers above run every test; this drives one, with the summary line that says
# whether it passed. It is a recipe rather than a hand-rolled `cargo nextest`
# invocation beside those tiers, which would be a second definition of what running
# a test means.
# Run one journey by name, e.g. `just test-one a_session_cuts_a_borrowing_clone`.
test-one name:
    @name={{quote(name)}}; cargo nextest run --workspace --locked -E "test($name)" --no-fail-fast --status-level fail

# Drives the compiled binary as a subprocess — never an in-process `main()`.
# The end-to-end binary journeys in isolation: the binary's and the scripts' (also run by
# `test`/`check`), uninstrumented.
test-e2e:
    @bash scripts/nx.sh run-many -t test-quick -p onevcs-e2e onevcs-scripts-e2e

# Build the docs with warnings denied (kept in the gate so doc links don't rot).
_crate-doc:
    @RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps --locked --quiet

# Run the CLI, e.g. `just run repos --audit-gates`.
run *ARGS:
    cargo run --locked --quiet --bin onevcs -- {{ARGS}}

# Upgrade dependencies, then re-run the deterministic gate.
upgrade:
    @cargo update --quiet
    @npm update --silent --no-audit --no-fund
    @just check

# Separate from `check`: `cargo deny` needs a network-fetched advisory DB. The
# uncached `workspace:deps-check` target, because the audit is of the whole graph.
# Advisory + license audit and unused-dependency check.
deps-check:
    @bash scripts/nx.sh run workspace:deps-check

# The `workspace:deps-check` target's body.
_deps-check:
    @command -v cargo-deny >/dev/null || { echo "cargo-deny not installed: cargo install cargo-deny --locked" >&2; exit 1; }
    @command -v cargo-machete >/dev/null || { echo "cargo-machete not installed: cargo install cargo-machete --locked" >&2; exit 1; }
    @cargo deny --log-level error check
    @# machete prints the unused deps it finds on stdout, so keep it: hiding them
    @# would leave a failing gate with no actionable detail.
    @cargo machete

# Separate from `check`: fetching the baseline needs the network, and the answer
# is about the last release rather than about this branch.
# What `semver_check = true` makes release-plz ask, asked before you push.
semver-check:
    @command -v cargo-semver-checks >/dev/null || { echo "cargo-semver-checks not installed: cargo install cargo-semver-checks --locked" >&2; exit 1; }
    @cargo semver-checks check-release --workspace

# Separate from `check`: it needs `release-plz`, which the gate does not install.
# CI's `release-pr` job runs it with the version `release-plz.yml` pins, because a
# release PR is cut on a push to main — after every pull-request check has passed —
# and a tree it breaks is only seen then. See scripts/release-pr-check.sh.
# Prove a release PR cut from REF (default HEAD, committed state) still bootstraps.
release-pr-check ref="HEAD":
    @bash scripts/release-pr-check.sh {{quote(ref)}}

# The journeys that hold release-pr-check to what it proves, run against the real
# `release-plz` at the version `release-plz.yml` pins — they refuse any other — so
# outside `check` and `gate`, which do not install it. CI's `release-pr` job runs
# this after `release-pr-check`. See crates/onevcs/tests/release_pr/main.rs. It runs
# as the uncached `onevcs-release-pr:release-pr-journeys` target.
release-pr-journeys:
    @bash scripts/nx.sh run onevcs-release-pr:release-pr-journeys

# The `onevcs-release-pr:release-pr-journeys` target's body.
_release-pr-journeys:
    @cargo nextest run --workspace --locked -E 'binary(release_pr)' --status-level fail

# The journeys over `just lint-llm-diff`, through the real Nx and the installed
# llmlint with a stand-in for the model call, so outside `check`, which does not
# install llmlint. CI's `llmlint` job runs this after `just setup-llmlint`. It runs as
# the cached `onevcs-lint-llm-diff:journeys` target, keyed on what the tier reads.
# Drive the judged tier's recipe over a throwaway copy of this repository.
lint-llm-diff-journeys:
    @bash scripts/nx.sh run onevcs-lint-llm-diff:journeys

# Nx runs this, never a person: run directly it skips the target's cache key, so a
# pass would not be replayed and a change to what the tier reads would not re-run it.
_lint-llm-diff-journeys:
    @RUSTFLAGS="${RUSTFLAGS:+$RUSTFLAGS }-D warnings" cargo nextest run --workspace --locked -E 'binary(lint_llm_diff)' --status-level fail

# Reads the floor from Cargo.toml's `rust-version`; that toolchain must be
# installed (`rustup toolchain install <version>`). Warnings are errors here too.
# The uncached `workspace:msrv` target, outside `check`: it needs that toolchain.
# Build under the declared MSRV.
msrv:
    @bash scripts/nx.sh run workspace:msrv

# The `workspace:msrv` target's body.
_msrv:
    @RUSTFLAGS="-D warnings" cargo +{{msrv-version}} check --workspace --locked --all-targets --quiet \
      || { echo "the {{msrv-version}} floor no longer builds — install that toolchain, or raise rust-version in Cargo.toml (and clippy.toml)" >&2; exit 1; }

# Ensures `just`, verifies the rest, then runs setup-llmlint. Runs automatically
# via the Claude Code SessionStart hook; this is the manual entry point.
# Provision the dev toolchain for a session. Idempotent, no-ops in CI.
session-setup:
    ./scripts/session-setup.sh

# Install/refresh the llmlint toolchain (oneharness + llmlint). Idempotent.
setup-llmlint:
    ./scripts/setup-llmlint.sh

# Kept OUT of `check` on purpose: the deterministic gate stays offline and
# credential-free. Config is the composed `llmlint.yml`.
# LLM-judge lint — the non-deterministic, harness-backed tier.
lint-llm *paths:
    @command -v llmlint >/dev/null 2>&1 || { echo "llmlint not installed — run 'just setup-llmlint'" >&2; exit 1; }
    llmlint {{paths}}

# CI runs this before the model tier so a broken config fails in milliseconds
# instead of spending a harness call.
# Fast, deterministic llmlint gate — no model calls, no harness credential.
lint-llm-validate *args:
    @command -v llmlint >/dev/null 2>&1 || { echo "llmlint not installed — run 'just setup-llmlint'" >&2; exit 1; }
    llmlint validate {{args}}

# --- Terminal screenshots (informational; never part of `check` or CI's gate) ---
# Deterministic SVGs of the real CLI's output over a scratch host built the way the
# e2e tier builds one, rendered by `freeze` from a vendored pinned font, and
# gated/galleried/PR-commented by screencomp (see screenshots/AGENTS.md). Out of the
# gate like `deps-check` and `semver-check`; CI's Visual-docs workflow owns the
# comparison; `just screenshots-bless` refreshes this host's baseline on demand.

# Install the pinned screenshot renderer (`freeze`) on demand. Needs Go.
screenshots-tools:
    @command -v go >/dev/null || { echo "go not found: needed to install freeze; see https://go.dev/dl" >&2; exit 1; }
    go install github.com/charmbracelet/freeze@v{{freeze-version}}
    @echo "installed freeze to $(go env GOPATH)/bin (ensure it is on PATH)"

# Drive the real release binary against the scratch host and render each scene to
# shots/current/<arch>/ and docs/screenshots/. Needs `freeze` on PATH.
# Capture the terminal screenshots.
screenshots:
    @bash scripts/screenshots.sh

# Regenerate the animated hero GIF (docs/screenshots/demo.gif — one change's whole
# life, the event stream arriving as the publication runs). Like the stills it drives
# the REAL release binary against the same scratch host, then renders faithful frames
# with the vendored JetBrains Mono (Pillow only — no ttyd/ffmpeg). Informational and
# NOT hash-gated (a GIF is not byte-reproducible), so regenerate on demand and commit.
# Needs Python 3 + Pillow (`pip install Pillow`).
# Regenerate the animated hero GIF (docs/screenshots/demo.gif).
screenshots-gif:
    @command -v python3 >/dev/null || { echo "python3 not found: needed to render the demo GIF" >&2; exit 1; }
    @python3 -c "import PIL" 2>/dev/null || { echo "Pillow not installed: pip install Pillow" >&2; exit 1; }
    @cargo build --release --locked --bin onevcs
    @python3 scripts/demo-gif.py

# Refresh the committed baseline manifest from a fresh capture, after an INTENDED
# output change. There is one lane per arch in [capture].arches (screencomp.toml) and
# this refreshes THIS host's lane, named by scripts/host-arch.sh to match CI.
# Commit shots/baseline/ + docs/screenshots/ together.
# Recapture and refresh this host's committed baseline after an intended change.
screenshots-bless: screenshots
    @bash scripts/bless-baseline.sh
    @echo "baseline refreshed for the $(bash scripts/host-arch.sh) lane; commit shots/baseline/ + docs/screenshots/"

# The blocking `llmlint` PR check; `just gate` runs it before you push. It runs the
# cached Nx `workspace:lint-llm-diff` target, which is the llmlint CLI itself, keyed
# on the tree, the resolved base commit and `llmlint fingerprint`; arguments after
# the base are Nx's, so `just lint-llm-diff <base> --skip-nx-cache` re-judges.
# llmlint scoped to the files this branch changed since it forked from main.
[positional-arguments]
lint-llm-diff base="origin/main" *nx_args:
    #!/usr/bin/env bash
    set -euo pipefail
    base_sha="$(git rev-parse --verify --quiet "$1^{commit}")" || {
      echo "lint-llm-diff: '$1' does not resolve to a commit" >&2
      exit 1
    }
    shift
    echo "lint-llm-diff: judging against base $base_sha"
    # Nx resolves a run-commands task on its child's `exit` before reading its pipes,
    # so a fast-failing task's output is lost when Nx's stdout is not a terminal; the
    # spike-nx-output-loss report measured none lost with this set. Remove it once Nx
    # collects run-commands output on `close`.
    export NX_RUN_COMMANDS_DIRECTLY=false
    LLMLINT_DIFF_BASE_SHA="$base_sha" ONEVCS_NX_SHOW_OUTPUT=1 \
      exec bash scripts/nx.sh run workspace:lint-llm-diff "$@"

# Provision the private workflow tooling through the same bootstrap recipe convention.
_github-workflows-bootstrap:
    @bash .github/bootstrap.sh

# Workflow scheduling reports use the same released checker as the root budgets.
_github-workflows-budgets:
    @set -o pipefail; "{{onebudgetspec-root}}/bin/onebudgetspec" check .github/budgets.yaml --json --save-results budget-reports/github-workflows.json | node .github/budget-verdict.mjs

# Real native release packaging, isolated from blanket check and publishing.
release-packaging:
    @bash scripts/nx.sh run onevcs-scripts-e2e:release-packaging

# Host-sized workloads run only on the release sweep or explicit request.
workload:
    @bash scripts/nx.sh run-many -t workload

_pool-workload:
    @RUSTFLAGS="${RUSTFLAGS:+$RUSTFLAGS }-D warnings" cargo build -p onevcs --bin onevcs --release --locked --quiet
    @RUSTFLAGS="${RUSTFLAGS:+$RUSTFLAGS }-D warnings" ONEVCS_POOL_WORKLOAD_BINARY="$PWD/target/release/onevcs" cargo nextest run -p onevcs --test pool-workload --locked --status-level fail {{recovery-no-tests}}
    @"{{onebudgetspec-root}}/bin/onebudgetspec" check crates/onevcs/tests/pool-workload/budgets.yaml --save-results budget-reports/pool-workload.json

# What recording costs each `gh` call, over the release binary. The figures are judged by the
# `budgets` target, which reads what this and the CI-fetch journeys wrote.
_usage-workload-test:
    @RUSTFLAGS="${RUSTFLAGS:+$RUSTFLAGS }-D warnings" cargo build -p onevcs --bin onevcs --release --locked --quiet
    @RUSTFLAGS="${RUSTFLAGS:+$RUSTFLAGS }-D warnings" ONEVCS_USAGE_WORKLOAD_BINARY="$PWD/target/release/onevcs" cargo nextest run -p onevcs --test usage-workload --locked --status-level fail {{recovery-no-tests}}

_usage-workload-budgets:
    @[ -x "{{onebudgetspec-root}}/bin/onebudgetspec" ] \
      || { echo "onebudgetspec {{onebudgetspec-version}} is missing; run 'just bootstrap', then retry" >&2; exit 1; }
    @"{{onebudgetspec-root}}/bin/onebudgetspec" check crates/onevcs/tests/usage-workload/budgets.yaml --save-results budget-reports/usage-workload.json

# What the reads a host command waits on cost over a host's history, and what each answers,
# over the release binary. The measurement runs first and alone, so no journey is timed with it;
# the `budgets` target judges the record it writes.
_history-workload-test:
    @RUSTFLAGS="${RUSTFLAGS:+$RUSTFLAGS }-D warnings" cargo build -p onevcs --bin onevcs --example history_asks --release --locked --quiet
    @just _history-workload-run 'test(/^budgets::/)'
    @just _history-workload-run 'not test(/^budgets::/)'

_history-workload-run filter:
    @RUSTFLAGS="${RUSTFLAGS:+$RUSTFLAGS }-D warnings" ONEVCS_HISTORY_WORKLOAD_BUILD="$PWD/target/release" cargo nextest run -p onevcs --test history-workload --locked --status-level fail -E {{quote(filter)}} {{coverage-script-no-tests}}

_history-workload-budgets:
    @[ -x "{{onebudgetspec-root}}/bin/onebudgetspec" ] \
      || { echo "onebudgetspec {{onebudgetspec-version}} is missing; run 'just bootstrap', then retry" >&2; exit 1; }
    @"{{onebudgetspec-root}}/bin/onebudgetspec" check crates/onevcs/tests/history-workload/budgets.yaml --save-results budget-reports/history-workload.json

_usage-action-bootstrap:
    @npm ci --prefix actions/github-usage --ignore-scripts --no-audit --no-fund --silent \
      || { echo "cannot install the usage action's development tools — check registry access, then re-run 'just bootstrap'" >&2; exit 1; }

# Bundle the locked artifact client into the dist/ a runner runs the action from.
usage-action-bundle:
    @node actions/github-usage/build.mjs

_usage-action-lint:
    @for file in actions/github-usage/*.mjs actions/github-usage/*/*.mjs; do node --check "$file" || exit 1; done

_usage-action-test:
    @node actions/github-usage/build.mjs --check
    @RUSTFLAGS="${RUSTFLAGS:+$RUSTFLAGS }-D warnings" cargo build -p onevcs --bin onevcs --release --locked --quiet
    @just _usage-action-journeys target/release/onevcs

# The same journeys over a debug build, which the cross-platform legs compile in less time.
_usage-action-test-quick:
    @RUSTFLAGS="${RUSTFLAGS:+$RUSTFLAGS }-D warnings" cargo build -p onevcs --bin onevcs --locked --quiet
    @just _usage-action-journeys target/debug/onevcs

_usage-action-journeys binary:
    @ONEVCS_USAGE_ACTION_BINARY="{{binary}}" node --test --test-reporter=dot actions/github-usage/test/action.test.mjs

_usage-action-budgets:
    @[ -x "{{onebudgetspec-root}}/bin/onebudgetspec" ] \
      || { echo "onebudgetspec {{onebudgetspec-version}} is missing; run 'just bootstrap', then retry" >&2; exit 1; }
    @"{{onebudgetspec-root}}/bin/onebudgetspec" check actions/github-usage/budgets.yaml --save-results budget-reports/usage-action.json

# --- Pool maintenance (onevcs.toml declares it; onevcs runs it in idle warm slots) ---

# The released pruner the maintenance runs, pinned once; bootstrap installs exactly it.
prune-superseded-version := "0.1.1"

# Every directory this repository's cargo builds write to: the `target-dir` that
# `.cargo/config.toml` sets, which the `compat/` workspace beneath it inherits.
pool-maintenance-targets := "target"

# Remove superseded cargo builds older than two days, keeping each unit's newest.
pool-maintenance:
    @cargo-prune-superseded --keep-within 2d {{pool-maintenance-targets}}

# The `pool-maintenance:bootstrap` target. Skips the install when that release is the
# one already on PATH.
_pool-maintenance-bootstrap:
    @[ "$(cargo-prune-superseded --version 2>/dev/null)" = "cargo-prune-superseded {{prune-superseded-version}}" ] \
      || cargo install --locked --quiet cargo-prune-superseded --version {{prune-superseded-version}} \
      || { echo "cargo-prune-superseded {{prune-superseded-version}} could not be installed; check network access to crates.io, then re-run 'just bootstrap'" >&2; exit 1; }

# Builds the repository twice, so no per-change target reaches it: the release sweep
# runs it after its gate, and anyone may run it by name.
# Measure one steady-state pool maintenance pass against its host budget.
pool-maintenance-budget:
    @bash scripts/nx.sh run pool-maintenance:budgets-host

_pool-maintenance-budgets:
    @[ -x "{{onebudgetspec-root}}/bin/onebudgetspec" ] \
      || { echo "onebudgetspec {{onebudgetspec-version}} is missing; run 'just bootstrap', then retry" >&2; exit 1; }
    @"{{onebudgetspec-root}}/bin/onebudgetspec" check pool-maintenance/budgets.yaml --label host --save-results budget-reports/pool-maintenance.json
