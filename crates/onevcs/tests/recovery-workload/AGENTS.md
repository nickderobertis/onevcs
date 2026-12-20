# Recovery workload journeys

`onevcs-recovery:test` builds both full-size real-Git workloads once per
invocation and writes their
validated timing/counting records, invocation identity and producing binary to
`target/budget-records/`. `onevcs:budgets` depends on that edge and only reads
those artifacts through the released onebudgetspec checker. Nx restores the
whole artifact directory together; a failed producer invalidates earlier
records before compilation starts. `just recoverable-journeys` regenerates the
same evidence without unrelated journeys. Keep these full workloads on their
own edge: an ordinary e2e edit must not rebuild them.

`churn.rs` drives the same fixtures under a concurrent ref writer with transport
configuration set, held to the registered warm thresholds; it records no
telemetry. Every workload test takes `exclusive()` first, so the timed journey's
clock never carries another workload's load.

The latency budgets are the library call a Stop hook makes, timed inside a running
process: `crates/onevcs/examples/recoverable_latency.rs`, built in release by the
recovery recipes and named by `ONEVCS_RECOVERY_LATENCY`, makes ten
`recoverable_matching` calls per mode (`warm` after one priming call, `cold` with
every cache under `cache/recoverable/v1` removed before each) and the journey holds
every call's rows to an `uncached` read (a `GIT_*` override refuses proofs and
in-process reads). `scripts/recoverable-latency-budget.mjs` reports the median wall time
(the mean of sorted calls five and six), retaining the maximum in its diagnostic.
Up to four scheduling outliers therefore cannot decide the verdict; persistent
decision slowdowns, including waits, still affect the middle calls. Keep all ten
calls and the unchanged thresholds: never filter samples by the host's load1.

`oracle-decision-{1,10}.json` hold onevcs 0.43.1's launcher-filtered Decision rows
— by count and the SHA-256 of the normalized rows, so the documents stay small — and
its cold Git count over the same fixtures, recorded by running the journey with
`ONEVCS_DECISION_BASELINE_BINARY` naming a 0.43.1 binary and
`ONEVCS_BASELINE_ORACLE_DIR` naming where to write them; with the binary named, every
read is also compared live. At the smaller workload the oracle holds each other
launcher's rows too, whose unselected sessions span every class.

`scoped.rs` counts, through an inotify watch, the session and stream records a warm
launcher read opens, before and after the host grows nine times its other launchers'
sessions and streams in the same identities; Linux only.

`boundary.rs` is the public boundary's budget journey: it builds
`onevcs_testing::boundary`'s workload, drives the release binary's `publish-branch`
and `export` over it, and writes `boundary.json` beside `recoverable.json`, stamped
with the same invocation, binary and source identity — the wrapper retracts both
together. The check's phases come from the binary's own `ONEVCS_BOUNDARY_DIAGNOSTICS`
line and its peak memory from `wait4`; `scripts/boundary-check-budget.mjs` is the only
reader, and `crates/onevcs/budgets.yaml` the only budget over it. It takes
`exclusive()` too, so neither workload's clock carries the other's load.

`draft_hold.rs` is the draft hold's budget journey: it publishes four `change-auto`
drafts through the release binary against scratch bare origins and the e2e tier's `gh`
stand-in (`tests/fixtures/gh`, a build input for that reason), the watch run at a
thirtieth of real time with every ratio of the real one, and counts what the stand-in
was asked. onevcs has no injectable clock, so the watch runs on the wall clock and a
loaded host's own cost per poll leaves it short of the real 120 polls; the record keeps
the polls made beside the requests, and the reader holds the ratios, not the count.
It writes `draft-hold.json`, retracted with the other two records;
`crates/onevcs/scripts/draft-early-lift-budget.mjs` is the only reader, and
`crates/onevcs/budgets.yaml` the only budget over it.

`retire_hour.rs` is the retirement hour's budget journey: nineteen identities on the
e2e tier's `gh` stand-in, each answering for its own repository (`gh-state/repos/`), all
nineteen recorded in one legacy shared `publish-branch-<branch>` stream, then the hour
the plan names — eighteen `retire-finished` passes and two `sweep`s — on the release
binary. It counts what the stand-in's ledger and call log say each run asked, writes
`retire-hour.json`, retracted with the other records, and
`crates/onevcs/scripts/retire-hour-host-requests-budget.mjs` is the only reader.

`recovery_cleanup.rs` is the recovery cache's budget journey, over two workloads it records in
one `recovery-cleanup.json`: twenty base moves under six branches of 20,000 paths, and sessions
closed over 100,000 old entries until the cleanup is done. Its `PATH` leaves out the fixture's
counting `git`, which would add a shell to every start it times, and the entries are written one
by one rather than linked, because what deleting them costs is what is measured. Two readers,
`recovery-cache-size-budget.mjs` and `session-close-backlog-time-budget.mjs`, share
`recovery-cleanup-budget-record.mjs`.


`export-workload` must run with `--release`: its budget times the in-process
library, so a debug or coverage-instrumented build would measure different code.
Keep it outside the recoverable read's clock. Its source-download retry must
reuse the same source checkout and local LFS cache after the upload refusal;
rebuilding either would measure another cold attempt instead of a retry.

`host.rs` is the host-shaped budget journey. Every warm sample starts from the state
`AgedHost::restore` re-establishes, because each read refreshes the records and a sample
taken after one would measure nothing moved. Its samples stay out of the
`--scale 1|10` workloads the other budgets read.

`holders.rs`'s oracle, `onevcs::testing::holders_proved_alone`, must stay the proof made
record by record with no recovery answer shared: held against another shared read, a
stale reuse would pass. Its history count is zero for a scoped read because that read
answers in process, so it guards one regression — a holder pass run outside the
recovery scope, which started 6126 git processes per read here.
