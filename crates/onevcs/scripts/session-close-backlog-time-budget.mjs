#!/usr/bin/env node
// Report the slowest session close that drained a full recovery cache, from the recorded
// telemetry; no onevcs, git or timer here.
import { reportRecoveryCleanup } from "./recovery-cleanup-budget-record.mjs";

reportRecoveryCleanup("session-close-backlog-time-budget.mjs", ({ backlog }) => {
  const told = close => `${close.wall_ms} ms (its pass ${close.pass_ms} ms, ${close.examined} files examined, ${close.removed} removed)`;
  return {
    value: Math.max(...backlog.closes.map(close => close.wall_ms)) / 1000,
    detail: `${backlog.older_format} older-format and ${backlog.current_format} current entries of ${backlog.entry_bytes} bytes, ` +
      `last written ${backlog.age_days} days ago; ${backlog.closes.map((close, at) => `close ${at + 1}: ${told(close)}`).join("; ")}; ` +
      `the same close over an empty cache: ${told(backlog.empty)}`,
  };
});
