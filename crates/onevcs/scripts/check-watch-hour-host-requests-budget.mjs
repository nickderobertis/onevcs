#!/usr/bin/env node
// Report the GitHub requests one hour of a publication's check watch spends, from the
// record the e2e check-execution journey wrote; no onevcs, git, stand-in or timer here.
import { report } from "@onebudgetspec/sdk";
import { hourRequests, journeyCommand, readCheckWatchRecord } from "./check-watch-hour-host-requests-budget-record.mjs";

if (process.argv.length > 2) {
  console.error(`check watch telemetry: expected no arguments, got ${process.argv.slice(2).join(" ")}\n` +
    "next: run it as 'node scripts/check-watch-hour-host-requests-budget.mjs' from crates/onevcs, as 'just budgets' does");
  process.exit(2);
}
try {
  const record = readCheckWatchRecord();
  const figure = hourRequests(record);
  const detail = `${record.executions} executions over ${record.polls} polls (${record.unchanged_polls} unchanged, ` +
    `${record.unchanged_poll_requests} requests on them, scaled to ${record.polls_an_hour} polls an hour); ` +
    `${record.first_read_requests} first-read requests, ${record.changed_poll_requests} on polls that changed, ` +
    `${(record.changed_poll_requests / Math.max(1, record.polls - record.unchanged_polls)).toFixed(1)} a changed poll; ` +
    `${record.log_downloads} log downloads in ${record.log_download_requests} requests, ${record.failed_log_fetches} failed; ` +
    `${record.not_modified} answered 304; ${record.change_check_events} change-check events`;
  if (!report(figure, detail)) {
    throw new Error("ONEBUDGETSPEC_RESULT is missing; invoke through 'just budgets'");
  }
} catch (error) {
  console.error(`check watch telemetry: ${error.message}\nnext: run '${journeyCommand}' to regenerate a current record`);
  process.exitCode = 1;
}
