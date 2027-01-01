// Read-only validation of the boundary question's record, shared by its budget entrypoint
// and its reader journeys. The e2e journey `boundary_questions.rs` writes it; nothing else does.
import { readFileSync } from "node:fs";
import Ajv from "ajv/dist/2020.js";
import { recordDirectory, repositoryRoot, sourceFingerprint } from "./check-watch-hour-host-requests-budget-record.mjs";

export { recordDirectory, repositoryRoot, sourceFingerprint };
export const journeyCommand =
  "just test-one a_day_of_processes_asking_about_eight_repositories_is_counted_for_its_budget";

// Read per call rather than at import, so a missing or broken schema reaches the caller's
// error handler and its next action.
function schema() {
  return JSON.parse(readFileSync(new URL("./boundary-question-requests-budget.schema.json", import.meta.url)));
}

export function dayRequests(record) {
  return record.requests_by_process.reduce((sum, requests) => sum + requests, 0);
}

export function readBoundaryQuestionRecord(directory = recordDirectory, sourceRoot = repositoryRoot) {
  const declared = schema();
  const ajv = new Ajv({ strict: false });
  for (const format of ["uint32", "uint64"]) {
    ajv.addFormat(format, { type: "number", validate: n => Number.isSafeInteger(n) && n >= 0 });
  }
  const validate = ajv.compile(declared);
  const record = JSON.parse(readFileSync(`${directory}/boundary-question.json`, "utf8"));
  if (!validate(record)) throw new Error(`incomplete telemetry: ${JSON.stringify(validate.errors)}`);
  if (record.version !== 1) throw new Error("foreign telemetry format");
  const workload = declared["x-workload"];
  if (record.build.source_sha256 !== sourceFingerprint(sourceRoot, workload.source_inputs)) {
    throw new Error("stale source/build inputs");
  }
  // The workload the budget names, or the figure is about some other day.
  const processes = record.requests_by_process.length;
  if (record.repositories !== workload.repositories || processes !== workload.processes) {
    throw new Error(`foreign workload: ${record.repositories} repositories over ${processes} processes`);
  }
  // The first process knew nothing and asked what a merge requires, so a day with no request
  // in it was never counted.
  if (record.requests_by_process[0] === 0) throw new Error("incomplete telemetry: the first process asked nothing");
  return record;
}
