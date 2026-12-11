// Read-only validation of the check watch's record, shared by its budget entrypoint and
// its reader journeys. The e2e journey `check_executions.rs` writes it; nothing else does.
import { readFileSync, readdirSync, statSync } from "node:fs";
import { createHash } from "node:crypto";
import { fileURLToPath } from "node:url";
import Ajv from "ajv/dist/2020.js";

// Compiled on first read rather than at import, so a missing or broken schema reaches
// the caller's error handler and its next action instead of failing module loading.
let compiled;
function schemaValidator() {
  if (!compiled) {
    const schema = JSON.parse(readFileSync(new URL("./check-watch-hour-host-requests-budget.schema.json", import.meta.url)));
    const ajv = new Ajv({ strict: false });
    for (const format of ["uint", "uint32", "uint64"]) ajv.addFormat(format, { type: "number", validate: n => Number.isSafeInteger(n) && n >= 0 });
    compiled = { schema, validate: ajv.compile(schema) };
  }
  return compiled;
}
const sha = bytes => createHash("sha256").update(bytes).digest("hex");
export const journeyCommand =
  "just test-one two_runs_sharing_check_names_are_each_reported_on_their_own_changes_and_logged_once";
export const recordDirectory = fileURLToPath(new URL("../../../target/budget-records/", import.meta.url));
export const repositoryRoot = fileURLToPath(new URL("../../../", import.meta.url));

// The digest of `[[path, sha256], …]` over every file under the inputs the schema names,
// sorted by path — the same digest the journey stamps its record with.
export function sourceFingerprint(root = repositoryRoot, inputs = schemaValidator().schema["x-workload"].source_inputs) {
  const files = [];
  const walk = relative => {
    const path = `${root}/${relative}`;
    if (statSync(path).isDirectory()) {
      for (const name of readdirSync(path)) walk(`${relative}/${name}`);
    } else {
      files.push(relative);
    }
  };
  for (const input of inputs) walk(input);
  files.sort();
  return sha(JSON.stringify(files.map(file => [file, sha(readFileSync(`${root}/${file}`))])));
}

// The hour's requests: the first reads, the polls on which something changed and the log
// downloads, each once, plus the polls on which nothing changed averaged and scaled to the
// hour's polls. No request is in both parts.
export function hourRequests(record) {
  const unchanged = record.unchanged_polls === 0 ? 0 : record.unchanged_poll_requests / record.unchanged_polls * record.polls_an_hour;
  return record.first_read_requests + record.changed_poll_requests + record.log_download_requests + unchanged;
}

export function readCheckWatchRecord(directory = recordDirectory, sourceRoot = repositoryRoot) {
  const { schema, validate } = schemaValidator();
  const record = JSON.parse(readFileSync(`${directory}/check-watch.json`, "utf8"));
  if (!validate(record)) throw new Error(`incomplete telemetry: ${JSON.stringify(validate.errors)}`);
  if (record.version !== 1) throw new Error("foreign telemetry format");
  if (record.build.source_sha256 !== sourceFingerprint(sourceRoot)) throw new Error("stale source/build inputs");
  // The workload the budget names, or the figure is about some other watch.
  const workload = schema["x-workload"];
  if (record.executions !== workload.executions || record.polls_an_hour !== workload.polls_an_hour) {
    throw new Error(`foreign workload: ${record.executions} executions at ${record.polls_an_hour} polls an hour`);
  }
  if (record.polls < workload.min_polls || record.unchanged_polls > record.polls) {
    throw new Error(`foreign workload: ${record.polls} polls, ${record.unchanged_polls} of them unchanged`);
  }
  // Requests spent on unchanged polls when there were none: `hourRequests` could not scale
  // them, so the figure would drop them rather than report them.
  if (record.unchanged_polls === 0 && record.unchanged_poll_requests > 0) {
    throw new Error(`incomplete telemetry: ${record.unchanged_poll_requests} requests on no unchanged poll`);
  }
  const parts = record.first_read_requests + record.changed_poll_requests + record.unchanged_poll_requests + record.log_download_requests;
  if (parts !== record.requests || record.log_downloads > record.executions || record.change_check_events < record.executions) {
    throw new Error("incomplete telemetry: its parts do not add up to the watch it describes");
  }
  return record;
}
