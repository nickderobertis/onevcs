//! SPIKE (github-usage-profiling-2026-12-11/spike-visual): a hard-coded mock of the
//! proposed `onevcs usage report`, printed over fixed fixture data so its two views can
//! be screenshotted for the design document. Nothing here reads a ledger, a record or
//! the host; nothing it produces lands.

use crate::Result;

/// What both views share: which window, and how its account total divides between
/// what was recorded, what one CI job's bracket estimates, and the remainder.
const HEADER: &str = "\
GitHub usage · core window (REST) · last exhausted
  window        2026-12-11 13:52:07 → 14:52:07 UTC
  exhausted     14:27:31 UTC, 24m36s before its reset at 14:52:07 UTC

  account total     5,000 of 5,000   (GitHub's own count for the window)
  recorded          4,391   87.8%    charged calls, every machine and CI job
  estimated          ~214    4.3%    one CI job's unrecorded spend (estimate, see below)
  unattributed        395    7.9%    account total less recorded and estimated
  after exhaustion  1,912            refused, not charged (shown apart below)
";

/// The default view: every grouping of the recorded calls, then the refused ones.
const DEFAULT_VIEW: &str = "
Recorded calls before exhaustion: 4,391

  MACHINE                    CALLS  SHARE
  dana-wsl (this host)       3,102  70.6%
  dana-mac                   1,126  25.6%
  github-actions               163   3.7%

  CI JOB                                           RECORDED  ESTIMATED
  acme-corp/widgets · release.yml / release-plz          41  ~214 (estimate)
  acme-corp/widgets · release.yml / publish             122  -

  TOOL                       CALLS  SHARE
  onevcs                     1,864  42.5%
  gh (pass-through)          1,743  39.7%
  onetaskgraph                 784  17.9%

  CALLER                                 CALLS  SHARE
  onepipeline launch · branch scan       1,412  32.2%
  claude agent shell                     1,077  24.5%
  onepipeline engine · board write-back    896  20.4%
  onefollowup groom                        538  12.3%
  just gate                                305   6.9%
  release.yml jobs                         163   3.7%

  CALL KIND                  CALLS  SHARE
  pulls · read               1,288  29.3%
  branches/refs · read       1,104  25.1%
  checks/actions · read        832  18.9%
  issues · read                655  14.9%
  issues/pulls · write         512  11.7%

Calls after exhaustion (refused, not charged): 1,912

  MACHINE    TOOL           CALLER                                 CALLS
  dana-wsl   gh             claude agent shell                       744
  dana-wsl   onevcs         onepipeline launch · branch scan         611
  dana-mac   onetaskgraph   onefollowup groom                        402
  dana-wsl   onevcs         onepipeline engine · board write-back    155

Estimated (not recorded): ~214
  acme-corp/widgets · release.yml / release-plz, 14:08:14 → 14:19:52 UTC
  start/end rate-limit readings less the 41 calls recorded between them; tools: release-plz
  An estimate, never apportioned between overlapping jobs.

Unattributed: 395 — spent by nothing that records (an uninstrumented machine, job or app).
";

/// The same window grouped by one record label.
const BY_RUN_VIEW: &str = "
Recorded calls before exhaustion, by label:onepipeline.run_id

  ONEPIPELINE.RUN_ID                    RECORDED  SHARE  AFTER EXHAUSTION
  r-20261211-0412-usage-profiling          1,240  28.2%               402
  r-20261211-0337-boundary-export          1,018  23.2%               611
  r-20261210-2205-camera-alignment           707  16.1%               155
  (no label)                               1,426  32.5%               744
  total                                    4,391 100.0%             1,912

  (no label) is every recorded call made outside a onepipeline run: an agent shell,
  a person at a terminal, or a CI job.

Estimated (not recorded): ~214 · Unattributed: 395 — neither carries a label.
";

/// Print the mock report: the default view, or the same window grouped by `by`.
pub fn report(by: Option<&str>) -> Result<u8> {
    print!("{HEADER}");
    match by {
        Some(_) => print!("{BY_RUN_VIEW}"),
        None => print!("{DEFAULT_VIEW}"),
    }
    Ok(0)
}
