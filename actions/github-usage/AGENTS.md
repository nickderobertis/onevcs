# The github-usage action

Instructions that are true of `actions/github-usage` and nowhere else.

> `CLAUDE.md` beside this file is a symlink to it — edit `AGENTS.md` only.

Its surface is the amendment in `docs/contract.md`. These are easy to undo:

- **A runner runs it from the checkout and installs nothing.** `src/` runs as it is written,
  on Node's own modules; the one dependency is `dist/artifact.cjs`, the published
  `@actions/artifact` bundled unmodified.
- **The binary comes from the npm registry**, which states the digest to hold it to and is not
  GitHub: a lookup of a Release's assets would be a request of the quota being measured.
- **Each thing that can go wrong is its own `attempt()`**, so that what does not depend on it
  goes on.
- **Its version is `crates/onevcs/Cargo.toml`'s**, read from the repository the runner
  unpacked around it. A change here alone releases nothing, as `release-plz.toml` says of
  everything outside `crates/onevcs/`: it ships with the next `onevcs` release.
- **The job's identity comes through `inputs` whose defaults the runner evaluates.** An
  adopting workflow sets none of them.
- **The contract states the instance key and the artifact's name**, and the journeys read both
  from `crates/onevcs/tests/fixtures/usage-ci-job.json`, which the contract suite holds to it.
  Change the contract first, then that copy.
