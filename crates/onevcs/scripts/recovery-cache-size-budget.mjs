#!/usr/bin/env node
// Report the disk space the recovery cache holds after a busy stretch, from the recorded
// telemetry; no onevcs, git or timer here.
import { reportRecoveryCleanup } from "./recovery-cleanup-budget-record.mjs";

reportRecoveryCleanup("recovery-cache-size-budget.mjs", ({ stretch }) => {
  const part = name => `${name}/ ${stretch[name].bytes} bytes in ${stretch[name].files} files`;
  return {
    value: stretch.everything.allocated_bytes / 1e6,
    detail: `${stretch.branches} branches of ${stretch.paths} paths over ${stretch.moves} base moves; ` +
      `${part("git")}, ${part("stores")}, ${part("uses")}; ${stretch.written} entries written and ${stretch.removed} removed; ` +
      `${stretch.unnamed} entries no uses record names; the last read opened ${stretch.last_read_opened_bytes} bytes; ` +
      `reads took ${Math.min(...stretch.reads_ms)} to ${Math.max(...stretch.reads_ms)} ms`,
  };
});
