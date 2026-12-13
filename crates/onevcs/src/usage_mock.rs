//! SPIKE (github-usage-profiling-2026-12-11/spike-visual): a hard-coded mock of the
//! proposed `onevcs usage report`, printed over fixed fixture data so its three views can
//! be screenshotted for the design document. Records stay where the requests were made
//! — each machine in its own store, each CI job in its own artifact — so the report
//! reads this machine's store and, only with `--ci`, the CI jobs' artifacts it fetches.
//! Every record names the manager session it was made from, or none (the sampler's and
//! the CI jobs' records name none). Nothing here reads a store, an artifact or the
//! host; nothing it produces lands.

use crate::Result;

/// What every view shares: which window, which sources the report read, and how the
/// account total divides between what was recorded and the spend the report did not
/// read.
const HEADER: &str = "\
GitHub usage · core window (REST) · last exhausted
  window        2026-12-11 13:52:07 → 14:52:07 UTC
  exhausted     14:27:31 UTC, 24m36s before its reset at 14:52:07 UTC

  sources       this machine: dana-wsl (its own store)
                CI (--ci registered): 3 repositories asked, 2 job instances found,
                  fetch spent 9 GitHub requests (recorded as this report's own calls)

  account total     5,000 of 5,000   GitHub's own count for the window
  recorded          3,265   65.3%    this machine and the 2 CI jobs fetched
  unattributed      1,735   34.7%    spend this report did not read (see below)
  after exhaustion  1,548            refused, not charged (shown apart below)
";

/// The default view: every grouping of the recorded calls, then the refused ones.
const DEFAULT_VIEW: &str = "
Recorded calls before exhaustion: 3,265

  MACHINE                    CALLS  SHARE
  dana-wsl (this machine)    3,102  95.0%
  (CI jobs, below)             163   5.0%

  CI JOB (fetched from its artifact)             RUN      CALLS  SHARE
  acme-corp/widgets · release.yml / release-plz  9284113     41   1.3%
  acme-corp/widgets · release.yml / publish      9284113    122   3.7%

  TOOL                       CALLS  SHARE
  onevcs                     1,580  48.4%
  gh (pass-through)          1,264  38.7%
  onetaskgraph                 421  12.9%

  CALLER                                 CALLS  SHARE
  onepipeline launch · branch scan       1,112  34.1%
  claude agent shell                       897  27.5%
  onepipeline engine · board write-back    690  21.1%
  just gate                                403  12.3%
  release.yml jobs                         163   5.0%

  CALL KIND                  CALLS  SHARE
  pulls · read                 958  29.3%
  branches/refs · read         884  27.1%
  checks/actions · read        640  19.6%
  issues · read                431  13.2%
  issues/pulls · write         352  10.8%

Calls after exhaustion (refused, not charged): 1,548

  MACHINE / CI JOB         TOOL     CALLER                                 CALLS
  dana-wsl                 gh       claude agent shell                       744
  dana-wsl                 onevcs   onepipeline launch · branch scan         611
  dana-wsl                 onevcs   onepipeline engine · board write-back    155
  release.yml / publish    onevcs   release.yml jobs                          38

Unattributed: 1,735 — spend this report did not read
  other machines, CI jobs not fetched, and tools that call GitHub without gh;
  attributed to no tool, job or caller.
";

/// The same window grouped by one record label.
const BY_RUN_VIEW: &str = "
Recorded calls before exhaustion, by label:onepipeline.run_id

  ONEPIPELINE.RUN_ID                    RECORDED  SHARE  AFTER EXHAUSTION
  r-20261211-0412-usage-profiling          1,240  38.0%               611
  r-20261211-0337-boundary-export          1,018  31.2%               155
  r-20261210-2205-camera-alignment           344  10.5%                 -
  (no label)                                 663  20.3%               782
  total                                    3,265 100.0%             1,548

  (no label) is every recorded call made outside a onepipeline run: an agent shell,
  a person at a terminal, or a CI job.

Unattributed (not read): 1,735 — carries no label.
";

/// The same window grouped by the manager session each record names.
const BY_MANAGER_SESSION_VIEW: &str = "
Recorded calls before exhaustion, by manager session

  MANAGER SESSION / ITS RUNS                      RECORDED  SHARE  AFTER EXHAUSTION
  3f9e2c71-5a4d-4b8e-9c13-7d20e6a1f845               2,570  78.7%             1,366
    its own calls                                      312                      600
    run r-20261211-0412-usage-profiling              1,240                      611
    run r-20261211-0337-boundary-export              1,018                      155
  b81d0e46-2c97-4f35-a6e8-91f4c3d7a502                 432  13.2%               144
    its own calls                                       88                      144
    run r-20261210-2205-camera-alignment               344                        -
  no manager session                                   263   8.1%                38
  total                                              3,265 100.0%             1,548

  A manager session is the top-level agent-harness session a person works in: its calls
  are its own, the processes it starts, and the runs it launches. no manager session is
  every record that names none: the sampler's, the CI jobs', and a person's own terminal.

Unattributed (not read): 1,735 — names no manager session.
";

/// Print the mock report: the default view, or the same window grouped by `by`. The
/// mock prints the `--ci registered` fixture whatever `ci` says.
pub fn report(by: Option<&str>, _ci: Option<&str>) -> Result<u8> {
    print!("{HEADER}");
    match by {
        Some("manager-session") => print!("{BY_MANAGER_SESSION_VIEW}"),
        Some(_) => print!("{BY_RUN_VIEW}"),
        None => print!("{DEFAULT_VIEW}"),
    }
    Ok(0)
}
