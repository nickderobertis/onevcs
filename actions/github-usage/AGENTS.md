# The github-usage action

Instructions that are true of `actions/github-usage` and nowhere else.

> `CLAUDE.md` beside this file is a symlink to it — edit `AGENTS.md` only.

Its surface is the amendment in `docs/contract.md`. These are easy to undo:

- **A runner runs it from the checkout and installs nothing.** `src/` runs as it is written,
  on Node's own modules; the one dependency is `dist/artifact.cjs`, the published
  `@actions/artifact` bundled unmodified. `just usage-action-bundle` makes it again after a
  change to `package-lock.json`, and the test refuses one that is stale.
- **No request of it may reach GitHub's API**, a failure's included: `budgets.yaml` is 0. The
  release download is the npm registry's for that reason.
- **Nothing it does may fail a job.** Each thing that can go wrong is an `attempt()`, which
  warns naming it; what does not depend on it goes on.
- **Its version is `crates/onevcs/Cargo.toml`'s**, read from the repository the runner
  unpacked around it. A change here alone releases nothing, as `release-plz.toml` says of
  everything outside `crates/onevcs/`: it ships with the next `onevcs` release.
- **The job's identity comes through `inputs` whose defaults the runner evaluates.** An
  adopting workflow sets none of them.
- **A job of this repository takes it or is listed as needing none** in
  `.github/tests/usage-action.test.mjs`.
