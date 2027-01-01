import { test } from "node:test";
import assert from "node:assert/strict";
import { mkdtempSync, writeFileSync, readFileSync, rmSync, mkdirSync, cpSync, symlinkSync } from "node:fs";
import { join } from "node:path";
import { tmpdir } from "node:os";
import { spawnSync } from "node:child_process";
import { fileURLToPath } from "node:url";
import { dayRequests, readBoundaryQuestionRecord, repositoryRoot, sourceFingerprint } from "./boundary-question-requests-budget-record.mjs";

const schema = JSON.parse(readFileSync(new URL("./boundary-question-requests-budget.schema.json", import.meta.url)));
const inputs = schema["x-workload"].source_inputs;
const scratch = () => process.env.ONEPIPELINE_NODE_SCRATCH_DIR || tmpdir();
function fixture(t) {
  const root = mkdtempSync(join(scratch(), "boundary-question-reader-"));
  t.after(() => rmSync(root, { recursive: true, force: true }));
  const record = {
    version: 1, build: { source_sha256: sourceFingerprint(repositoryRoot, inputs) },
    repositories: 8, requests_by_process: [1, 0, 0, 0],
  };
  const save = () => writeFileSync(join(root, "boundary-question.json"), JSON.stringify(record));
  save();
  return { root, record, save };
}

test("the day is every process's requests", t => {
  const f = fixture(t);
  assert.deepEqual(readBoundaryQuestionRecord(f.root), f.record);
  assert.equal(dayRequests(f.record), 1);
  assert.equal(dayRequests({ ...f.record, requests_by_process: [3, 1, 1, 1] }), 6, "a build that keeps nothing says so");
});

const refusals = {
  "a missing record": f => rmSync(join(f.root, "boundary-question.json")),
  "a malformed record": f => writeFileSync(join(f.root, "boundary-question.json"), "{broken"),
  "stale source inputs": f => { f.record.build.source_sha256 = "0".repeat(64); f.save(); },
  "a foreign format": f => { f.record.version = 2; f.save(); },
  "other repositories": f => { f.record.repositories = 7; f.save(); },
  "another number of processes": f => { f.record.requests_by_process.pop(); f.save(); },
  "a first process that asked nothing": f => { f.record.requests_by_process[0] = 0; f.save(); },
  "a count that is not one": f => { f.record.requests_by_process[1] = -1; f.save(); },
  "an unknown field": f => { f.record.extra = 3; f.save(); },
};
for (const [name, mutate] of Object.entries(refusals)) test(`reader refuses ${name}`, t => {
  const f = fixture(t);
  mutate(f);
  assert.throws(() => readBoundaryQuestionRecord(f.root));
});

test("the CLI reports the day's requests through the SDK, and names the producer on refusal", t => {
  const f = fixture(t);
  const records = join(f.root, "target", "budget-records");
  mkdirSync(records, { recursive: true });
  symlinkSync(fileURLToPath(new URL("../../../node_modules", import.meta.url)), join(f.root, "node_modules"), "dir");
  for (const path of [...inputs, "crates/onevcs/scripts"]) {
    cpSync(join(repositoryRoot, path), join(f.root, path), { recursive: true });
  }
  writeFileSync(join(records, "boundary-question.json"), JSON.stringify(f.record));
  const script = join(f.root, "crates", "onevcs", "scripts", "boundary-question-requests-budget.mjs");
  const result = join(f.root, "result.json");
  const run = (...args) => spawnSync(process.execPath, [script, ...args], { encoding: "utf8", env: { PATH: "", ONEBUDGETSPEC_RESULT: result } });
  const accepted = run();
  assert.equal(accepted.status, 0, accepted.stderr);
  const reported = JSON.parse(readFileSync(result, "utf8"));
  assert.equal(reported.value, 1);
  assert.equal(reported.detail, "8 repositories; requests by process, in order: 1, 0, 0, 0");
  const misused = run("extra");
  assert.equal(misused.status, 2);
  assert.match(misused.stderr, /expected no arguments, got extra/);
  rmSync(join(records, "boundary-question.json"));
  const refused = run();
  assert.equal(refused.status, 1);
  assert.match(refused.stderr, /next: run 'just test-one a_day_of_processes/);
});

test("the budget and its producer are wired where the onevcs project's budgets target reads them", () => {
  const read = path => JSON.parse(readFileSync(new URL(path, import.meta.url), "utf8").replace(/^\s*\/\/.*$/gm, ""));
  const crate = read("../project.json");
  const producer = read("../tests/e2e/project.json");
  assert.ok(crate.targets.budgets.inputs.includes("{projectRoot}/scripts/boundary-question-requests-budget*"));
  assert.ok(crate.targets.budgets.dependsOn.some(entry => entry.projects?.includes(producer.name)));
  assert.ok(producer.targets.test.outputs.includes("{workspaceRoot}/target/budget-records/boundary-question.json"));
  const budgets = readFileSync(new URL("../budgets.yaml", import.meta.url), "utf8");
  assert.match(budgets, /id: boundary-question-github-requests/);
  assert.match(budgets, /command: \[node, scripts\/boundary-question-requests-budget\.mjs\]/);
});
