import { test } from "node:test";
import assert from "node:assert/strict";
import { mkdtempSync, writeFileSync, readFileSync, rmSync, mkdirSync, cpSync, symlinkSync } from "node:fs";
import { join } from "node:path";
import { tmpdir } from "node:os";
import { spawnSync } from "node:child_process";
import { fileURLToPath } from "node:url";
import { hourRequests, readCheckWatchRecord, repositoryRoot, sourceFingerprint } from "./check-watch-hour-host-requests-budget-record.mjs";

const schema = JSON.parse(readFileSync(new URL("./check-watch-hour-host-requests-budget.schema.json", import.meta.url)));
const scratch = () => process.env.ONEPIPELINE_NODE_SCRATCH_DIR || tmpdir();
function fixture() {
  const root = mkdtempSync(join(scratch(), "check-watch-reader-"));
  const record = {
    version: 1, build: { source_sha256: sourceFingerprint() }, polls_an_hour: 120, polls: 32, unchanged_polls: 25,
    first_read_requests: 7, changed_poll_requests: 12, unchanged_poll_requests: 0, log_downloads: 48,
    log_download_requests: 48, failed_log_fetches: 0, not_modified: 88, requests: 67, executions: 48, change_check_events: 72,
  };
  const save = () => writeFileSync(join(root, "check-watch.json"), JSON.stringify(record));
  save();
  return { root, record, save };
}

test("reader accepts a complete current record", () => {
  const f = fixture();
  try { assert.deepEqual(readCheckWatchRecord(f.root), f.record); }
  finally { rmSync(f.root, { recursive: true, force: true }); }
});

test("the hour is the changed polls and logs once, and the unchanged polls scaled to the hour", () => {
  const f = fixture();
  try {
    assert.equal(hourRequests(f.record), 67, "a 304 costs nothing");
    // A build that stops sending conditional requests reports its true hour: three
    // reads on each of 25 unchanged polls is three a poll, 360 over the hour's 120.
    assert.equal(hourRequests({ ...f.record, unchanged_poll_requests: 75 }), 7 + 12 + 48 + 360);
  } finally { rmSync(f.root, { recursive: true, force: true }); }
});

const refusals = {
  "a missing record": f => rmSync(join(f.root, "check-watch.json")),
  "a malformed record": f => writeFileSync(join(f.root, "check-watch.json"), "{broken"),
  "stale source inputs": f => { f.record.build.source_sha256 = "0".repeat(64); f.save(); },
  "a foreign format": f => { f.record.version = 2; f.save(); },
  "too few executions": f => { f.record.executions = 24; f.save(); },
  "too few polls": f => { f.record.polls = schema["x-workload"].min_polls - 1; f.save(); },
  "another hour": f => { f.record.polls_an_hour = 60; f.save(); },
  "parts that do not add up": f => { f.record.requests = 66; f.save(); },
  "an unknown field": f => { f.record.extra = 3; f.save(); },
  "requests on no unchanged poll": f => {
    f.record.unchanged_polls = 0; f.record.unchanged_poll_requests = 2; f.record.first_read_requests -= 2; f.save();
  },
};
for (const [name, mutate] of Object.entries(refusals)) test(`reader refuses ${name}`, () => {
  const f = fixture();
  try { mutate(f); assert.throws(() => readCheckWatchRecord(f.root)); }
  finally { rmSync(f.root, { recursive: true, force: true }); }
});

test("the CLI reports the hour's requests through the SDK, and names the producer on refusal", () => {
  const f = fixture();
  try {
    const records = join(f.root, "target", "budget-records");
    mkdirSync(records, { recursive: true });
    symlinkSync(fileURLToPath(new URL("../../../node_modules", import.meta.url)), join(f.root, "node_modules"), "dir");
    for (const path of [...schema["x-workload"].source_inputs, "crates/onevcs/scripts"]) {
      cpSync(join(repositoryRoot, path), join(f.root, path), { recursive: true });
    }
    writeFileSync(join(records, "check-watch.json"), JSON.stringify(f.record));
    const script = join(f.root, "crates", "onevcs", "scripts", "check-watch-hour-host-requests-budget.mjs");
    const result = join(f.root, "result.json");
    const run = (...args) => spawnSync(process.execPath, [script, ...args], { encoding: "utf8", env: { PATH: "", ONEBUDGETSPEC_RESULT: result } });
    const accepted = run();
    assert.equal(accepted.status, 0, accepted.stderr);
    const reported = JSON.parse(readFileSync(result, "utf8"));
    assert.equal(reported.value, 67);
    for (const phrase of ["48 executions over 32 polls (25 unchanged", "48 log downloads in 48 requests", "88 answered 304"]) {
      assert.ok(reported.detail.includes(phrase), `${phrase}: ${reported.detail}`);
    }
    const misused = run("extra");
    assert.equal(misused.status, 2);
    assert.match(misused.stderr, /expected no arguments, got extra/);
    rmSync(join(records, "check-watch.json"));
    const refused = run();
    assert.equal(refused.status, 1);
    assert.match(refused.stderr, /check watch telemetry: /);
    assert.match(refused.stderr, /next: run 'just test-one two_runs_sharing_check_names/);
  } finally { rmSync(f.root, { recursive: true, force: true }); }
});

test("the budget and its producer are wired where the onevcs project's budgets target reads them", () => {
  // Nx reads project files as JSONC; the producer's carries line comments.
  const read = path => JSON.parse(readFileSync(new URL(path, import.meta.url), "utf8").replace(/^\s*\/\/.*$/gm, ""));
  const crate = read("../project.json");
  const producer = read("../tests/check-watch/project.json");
  assert.ok(crate.targets.budgets.inputs.includes("{projectRoot}/scripts/check-watch-hour-host-requests-budget*"));
  assert.ok(crate.targets.budgets.dependsOn.some(entry => entry.projects?.includes(producer.name)));
  assert.ok(!crate.targets.budgets.dependsOn.some(entry => entry.projects?.includes("onevcs-e2e")));
  assert.ok(crate.targets.coverage.dependsOn.some(entry => entry.projects?.includes(producer.name)));
  assert.ok(producer.targets.test.outputs.includes("{workspaceRoot}/target/budget-records/check-watch.json"));
  const budgets = readFileSync(new URL("../budgets.yaml", import.meta.url), "utf8");
  assert.match(budgets, /id: check-watch-hour-host-requests/);
  assert.match(budgets, /command: \[node, scripts\/check-watch-hour-host-requests-budget\.mjs\]/);
});
