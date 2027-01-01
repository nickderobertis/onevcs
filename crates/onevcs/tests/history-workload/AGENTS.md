# The history workload

Instructions true of `onevcs-history-workload` and nowhere else.

> `CLAUDE.md` beside this file is a symlink to it — edit `AGENTS.md` only.

- **The measurement runs first and alone** (`_history-workload-test`), so no journey is timed
  with it. `budgets.rs` keeps every process it ran and looks at no threshold; the `budgets`
  target judges the record.
- **The release programs are what is read through**, built by the recipe and named to the
  tests by `ONEVCS_HISTORY_WORKLOAD_BUILD`. Only a journey about one process asked again after
  another wrote reads in the test's own.
- **The published onevcs 0.78.1 is the real wheel**, which `just bootstrap` fetches through
  `scripts/ensure-released-onevcs.sh`. Without it that journey fails, never skips. Engines
  embedding that build share a state root with this one for as long as their runs live.
- **The project's inputs name the modules its reads run, one by one**, because Nx's affected
  selection does not read an exclusion. A new source file any of them uses joins that list in
  `project.json`, or a change to it never runs this workload.
