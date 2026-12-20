// Read-only validation of the recovery cleanup's record, shared by its two budget
// entrypoints and its reader journeys. Same producer, invocation and provenance as
// recovery's.
import { readFileSync } from "node:fs";
import { createHash } from "node:crypto";
import { fileURLToPath } from "node:url";
import Ajv from "ajv/dist/2020.js";
import { report } from "@onebudgetspec/sdk";
import { repositoryRoot, sourceFingerprint } from "../../../scripts/recoverable-build.mjs";

// Compiled on first read rather than at import, so a missing or broken schema reaches
// the caller's error handler and its next action instead of failing module loading.
let compiled;
function schemaValidator() {
  if (!compiled) {
    const schema = JSON.parse(readFileSync(new URL("./recovery-cleanup-budget.schema.json", import.meta.url)));
    const ajv = new Ajv({ strict: false });
    for (const format of ["uint", "uint32", "uint64"]) ajv.addFormat(format, { type: "number", validate: n => Number.isSafeInteger(n) && n >= 0 });
    ajv.addFormat("double", { type: "number", validate: Number.isFinite });
    compiled = { schema, validate: ajv.compile(schema) };
  }
  return compiled;
}
const sha = bytes => createHash("sha256").update(bytes).digest("hex");
const digest = text => typeof text === "string" && /^[a-f0-9]{64}$/.test(text);
const journeyCommand = "just recoverable-journeys";
export const recordDirectory = fileURLToPath(new URL("../../../target/budget-records/", import.meta.url));

export function readRecoveryCleanupRecord(directory = recordDirectory, sourceRoot = repositoryRoot) {
  const { schema, validate } = schemaValidator();
  const read = name => JSON.parse(readFileSync(`${directory}/${name}`, "utf8"));
  const expected = read("recoverable-invocation.json");
  if (expected.state !== "complete" || !digest(expected.run_id)) {
    throw new Error("producing invocation is missing or incomplete");
  }
  const record = read("recovery-cleanup.json");
  if (!validate(record)) throw new Error(`incomplete telemetry: ${JSON.stringify(validate.errors)}`);
  if (record.version !== 1) throw new Error("foreign telemetry format");
  if (record.build.run_id !== expected.run_id || record.build.binary !== expected.binary ||
      record.build.binary_sha256 !== expected.binary_sha256 || record.build.source_sha256 !== expected.source_sha256) throw new Error("stale or foreign invocation/build");
  if (!digest(record.build.source_sha256) || record.build.source_sha256 !== sourceFingerprint(sourceRoot)) {
    throw new Error("stale source/build inputs");
  }
  if (record.build.binary !== "onevcs" || !digest(record.build.binary_sha256) || sha(readFileSync(`${directory}/${record.build.binary}`)) !== record.build.binary_sha256) {
    throw new Error("current binary does not match the producing build");
  }
  // The workloads the budgets name, or the figures are about some other ones.
  const { stretch, backlog } = record;
  for (const [name, measured] of Object.entries({ stretch, backlog })) {
    for (const [field, size] of Object.entries(schema["x-workload"][name])) {
      if (measured[field] !== size) throw new Error(`foreign workload: ${name} ${field} ${measured[field]}, not ${size}`);
    }
  }
  if (stretch.reads_ms.length !== stretch.moves || stretch.reads_ms.some(ms => ms <= 0)) throw new Error("a read of the stretch is missing");
  const parts = [stretch.git, stretch.stores, stretch.uses];
  for (const field of ["files", "bytes", "allocated_bytes"]) {
    if (parts.reduce((sum, part) => sum + part[field], 0) > stretch.everything[field]) throw new Error(`the cache holds less than its parts: ${field}`);
  }
  // A cache that stored nothing is small for the wrong reason.
  if (stretch.git.files === 0 || stretch.written === 0 || stretch.last_read_opened_bytes === 0) throw new Error("the stretch stored or reused nothing");
  if (backlog.closes.length === 0 || backlog.closes.some((close, at) => close.more !== at + 1 < backlog.closes.length)) {
    throw new Error("the closes did not drain the backlog");
  }
  const removed = backlog.closes.reduce((sum, close) => sum + close.removed, 0);
  if (removed < backlog.older_format + backlog.current_format) throw new Error(`the closes removed ${removed} files, fewer than the backlog held`);
  for (const close of [...backlog.closes, backlog.empty]) {
    if (close.wall_ms <= 0 || close.removed > close.examined) throw new Error("incomplete close telemetry");
  }
  if (record.load1 < 0) throw new Error("incomplete detail");
  return record;
}

// One budget's entrypoint: read the record, and report what `measure` makes of it.
export function reportRecoveryCleanup(script, measure) {
  if (process.argv.length > 2) {
    console.error(`recovery cleanup telemetry: expected no arguments, got ${process.argv.slice(2).join(" ")}\n` +
      `next: run it as 'node scripts/${script}' from crates/onevcs, as 'just budgets' does`);
    process.exit(2);
  }
  try {
    const record = readRecoveryCleanupRecord();
    const { value, detail } = measure(record);
    if (!report(value, `invocation ${record.build.run_id}: ${detail}; at load1 ${record.load1}`)) {
      throw new Error("ONEBUDGETSPEC_RESULT is missing; invoke through 'just budgets'");
    }
  } catch (error) {
    console.error(`recovery cleanup telemetry: ${error.message}\nnext: run '${journeyCommand}' to regenerate complete current-build records`);
    process.exitCode = 1;
  }
}
