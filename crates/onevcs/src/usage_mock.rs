//! SPIKE (github-usage-profiling-2026-12-11/spike-visual): a hard-coded mock of the
//! proposed `onevcs usage report`, printed over fixed fixture data so its four views can
//! be screenshotted for the design document. Records stay where the requests were made
//! — each machine in its own store, each CI job in its own artifact — so the report
//! reads this machine's store and, only with `--ci`, the CI jobs' artifacts it fetches.
//! The account's total is the highest reading the recorded calls themselves carried:
//! nothing calls GitHub to take one, so a window with no recorded call has none. Nothing
//! here reads a store, an artifact or the host; nothing it produces lands.

use crate::Result;

/// What the three exhausted-window views share: which window, which sources the report
/// read, and how the account's total divides between what was recorded and the spend the
/// report did not read.
const HEADER: &str = "\
GitHub usage · core window (REST) · last exhausted
  window        2026-12-11 13:52:07 → 14:52:07 UTC
  exhausted     14:27:31 UTC, 24m36s before its reset at 14:52:07 UTC

  sources       this machine: dana-wsl (its own store)
                CI: 3 repositories listed, 2 job artifacts downloaded,
                  5 GitHub requests (a report stops at 60)
                  recorded as this report's own calls, counted below

  owner             account dana (tokens 3fa1c09b, 81d2e7f4)
  account total     5,000 of 5,000 used, read 14:27:31 from a recorded call
  recorded          3,143   62.9%    this machine and 1 of the 2 CI jobs downloaded
  unattributed      1,735 to 1,857   spend this report did not read (34.7% to 37.1%)
                    token 5be8d3f0, shown apart below, may be this same account:
                    1,735 if it is, 1,857 if it is not
  after exhaustion  1,510            refused, not charged (shown apart below)
";

/// The second owner of every exhausted-window view: one CI job's token whose account
/// this machine never learned. Its own calls follow, as the view groups them.
const TOKEN_HEADER: &str = "
────────────────────────────────────────────────────────────────────────────────────────
  owner             token 5be8d3f0 (fine-grained PAT), account unknown
  token total       4,987 of 5,000 used, read 14:26:58 from a recorded call
  recorded          122              1 of the 2 CI jobs downloaded
  unattributed      1,735 to 4,865   spend this report did not read
                    this token and account dana, above, may be one account:
                    1,735 if they are, 4,865 if they are not
  after exhaustion  38               refused, not charged
";

/// The default view: every grouping of the account's recorded calls, then the refused ones.
const DEFAULT_VIEW: &str = "
Recorded calls before exhaustion: 3,143

  MACHINE                    CALLS  SHARE
  dana-wsl (this machine)    3,102  98.7%
  (CI job, below)               41   1.3%

  CI JOB (fetched from its artifact)             RUN      CALLS  SHARE
  acme-corp/widgets · release.yml / release-plz  9284113     41   1.3%

  TOOL                       CALLS  SHARE
  onevcs                     1,458  46.4%
  gh (pass-through)          1,264  40.2%
  onetaskgraph                 421  13.4%

  CALLER                                 CALLS  SHARE
  onepipeline launch · branch scan       1,107  35.2%
  claude agent shell                       897  28.5%
  onepipeline engine · board write-back    690  22.0%
  just gate                                403  12.8%
  release.yml / release-plz                 41   1.3%
  onevcs usage report · CI fetch             5   0.2%

  CALL KIND                  CALLS  SHARE
  pulls · read                 918  29.2%
  branches/refs · read         884  28.1%
  checks/actions · read        580  18.5%
  issues · read                431  13.7%
  issues/pulls · write         330  10.5%

Calls after exhaustion (refused, not charged): 1,510

  MACHINE / CI JOB         TOOL     CALLER                                 CALLS
  dana-wsl                 gh       claude agent shell                       744
  dana-wsl                 onevcs   onepipeline launch · branch scan         611
  dana-wsl                 onevcs   onepipeline engine · board write-back    155

Unattributed: 1,735 to 1,857 — spend this report did not read
  other machines, CI jobs not fetched, and tools that call GitHub without gh;
  attributed to no tool, job or caller.
";

/// The apart token's calls in the default view.
const DEFAULT_TOKEN_VIEW: &str = "
Recorded calls before exhaustion: 122

  CI JOB (fetched from its artifact)             RUN      CALLS  SHARE
  acme-corp/widgets · release.yml / publish      9284113    122 100.0%

  TOOL     CALLER                 CALL KIND                CALLS  SHARE
  onevcs   release.yml / publish  checks/actions · read       60  49.2%
  onevcs   release.yml / publish  pulls · read                40  32.8%
  onevcs   release.yml / publish  issues/pulls · write        22  18.0%

Calls after exhaustion (refused, not charged): 38

  MACHINE / CI JOB         TOOL     CALLER                                 CALLS
  release.yml / publish    onevcs   release.yml / publish                     38
";

/// The same window grouped by one record label.
const BY_RUN_VIEW: &str = "
Recorded calls before exhaustion, by label:onepipeline.run_id

  ONEPIPELINE.RUN_ID                    RECORDED  SHARE  AFTER EXHAUSTION
  r-20261211-0412-usage-profiling          1,240  39.5%               611
  r-20261211-0337-boundary-export          1,018  32.4%               155
  r-20261210-2205-camera-alignment           344  10.9%                 -
  (no label)                                 541  17.2%               744
  total                                    3,143 100.0%             1,510

  (no label) is every recorded call made outside a onepipeline run: an agent shell,
  a person's own terminal, or a CI job.

Unattributed (not read): 1,735 to 1,857 — carries no label.
";

/// The apart token's calls grouped by the same label.
const BY_RUN_TOKEN_VIEW: &str = "
Recorded calls before exhaustion, by label:onepipeline.run_id

  ONEPIPELINE.RUN_ID                    RECORDED  SHARE  AFTER EXHAUSTION
  (no label)                                 122 100.0%                38

  (no label) is the CI job acme-corp/widgets · release.yml / publish.
";

/// The same window grouped by the manager session each record names.
const BY_MANAGER_SESSION_VIEW: &str = "
Recorded calls before exhaustion, by manager session

  MANAGER SESSION / ITS RUNS                      RECORDED  SHARE  AFTER EXHAUSTION
  3f9e2c71-5a4d-4b8e-9c13-7d20e6a1f845               2,570  81.8%             1,366
    its own calls                                      312                      600
    run r-20261211-0412-usage-profiling              1,240                      611
    run r-20261211-0337-boundary-export              1,018                      155
  b81d0e46-2c97-4f35-a6e8-91f4c3d7a502                 432  13.7%               144
    its own calls                                       88                      144
    run r-20261210-2205-camera-alignment               344                        -
  no manager session                                   141   4.5%                 -
  total                                              3,143 100.0%             1,510

  A manager session is the top-level agent-harness session a person works in: its calls
  are its own, the processes it starts, and the runs it launches. no manager session is
  every record that names none: the CI jobs' and a person's own terminal.

Unattributed (not read): 1,735 to 1,857 — names no manager session.
";

/// The apart token's calls grouped by manager session.
const BY_MANAGER_SESSION_TOKEN_VIEW: &str = "
Recorded calls before exhaustion, by manager session

  MANAGER SESSION / ITS RUNS                      RECORDED  SHARE  AFTER EXHAUSTION
  no manager session                                   122 100.0%                38

  no manager session is the CI job acme-corp/widgets · release.yml / publish.
";

/// A window this machine made no call in: no reading, so no total and no estimate.
const NO_CALL_VIEW: &str = "\
GitHub usage · core window (REST) · 2026-12-11 03:00 → 04:00 UTC

  sources       this machine: dana-wsl (its own store)
                CI: not asked for (no --ci)
                this report made no GitHub request

  This machine recorded no call in this window, so it has no reading of the account's
  total there. The report gives no figure and no estimate.
";

/// Print the mock report: a named `<from>..<to>` range prints the window with no recorded
/// call; anything else the last exhausted window, grouped by `by`. The mock prints the
/// `--ci registered` fixture for that window whatever `ci` says.
pub fn report(window: Option<&str>, by: Option<&str>, _ci: Option<&str>) -> Result<u8> {
    if window.is_some_and(|window| window.contains("..")) {
        print!("{NO_CALL_VIEW}");
        return Ok(0);
    }
    let (account, token) = match by {
        Some("manager-session") => (BY_MANAGER_SESSION_VIEW, BY_MANAGER_SESSION_TOKEN_VIEW),
        Some(_) => (BY_RUN_VIEW, BY_RUN_TOKEN_VIEW),
        None => (DEFAULT_VIEW, DEFAULT_TOKEN_VIEW),
    };
    print!("{HEADER}{account}{TOKEN_HEADER}{token}");
    Ok(0)
}
