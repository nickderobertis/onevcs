#!/usr/bin/env node
// Report the GitHub requests one host's day of questions about its repositories takes, from
// the record the e2e journey wrote; no onevcs, git, stand-in or timer here.
import { report } from "@onebudgetspec/sdk";
import { dayRequests, journeyCommand, readBoundaryQuestionRecord } from "./boundary-question-requests-budget-record.mjs";

if (process.argv.length > 2) {
  console.error(`boundary question telemetry: expected no arguments, got ${process.argv.slice(2).join(" ")}\n` +
    "next: run it as 'node scripts/boundary-question-requests-budget.mjs' from crates/onevcs, as 'just budgets' does");
  process.exit(2);
}
try {
  const record = readBoundaryQuestionRecord();
  const detail = `${record.repositories} repositories; requests by process, in order: ${record.requests_by_process.join(", ")}`;
  if (!report(dayRequests(record), detail)) {
    throw new Error("ONEBUDGETSPEC_RESULT is missing; invoke through 'just budgets'");
  }
} catch (error) {
  console.error(`boundary question telemetry: ${error.message}\nnext: run '${journeyCommand}' to regenerate a current record`);
  process.exitCode = 1;
}
