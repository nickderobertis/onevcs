# The usage-report crate

Instructions that are true of `crates/onevcs-usage-report` and nowhere else.

> `CLAUDE.md` beside this file is a symlink to it — edit `AGENTS.md` only.

It estimates nothing and asks for almost nothing. The amendment in `docs/contract.md` is the
surface and the stored shapes; these are easy to undo.

- **It depends on `onevcs-usage` and on no other crate of this repository.** `onevcs` links
  it, so whatever it needs of `onevcs` is a method of `Host`, implemented in
  `crates/onevcs/src/usage.rs`.
- **Its journeys drive the built `onevcs`**, so they are `tests/e2e/usage_store.rs` of that
  crate, run by this project's `test` target. One that reads a new file adds it to
  `journeySource` in `project.json`.
- **A call counts in the window its own time falls in, a total in the window its reading's
  `reset` names.** A job runs across a reset, and a burst borrows a neighbour's headers.
- **Coinciding windows prove nothing.** Only an `owners/` file joins two tokens; an unknown
  one widens a range (`window::remainder` reads every possible set without listing them).
- **Every request goes through `requests`**, which counts it and stops at 60, and
  `gh auth status` is never run: it asks GitHub once per account, so the signed-in
  accounts are read from `gh`'s own `hosts.yml`.
- **An account lookup is written down before it is sent**, under a lock held until it is
  answered. An `owners/` file this build cannot read counts as asked, never as unasked.
- **Every repository is listed before anything is downloaded**, and a listing the ceiling
  cut short keeps its `next_page`; without it a long listing never finishes.
- **An archive comes from a workflow anybody may have changed**: only `records/<day>/<file>`
  paths are written, under a bound on what they unpack to.
