import { test } from "node:test";
import assert from "node:assert/strict";
import { existsSync, mkdtempSync, writeFileSync, readFileSync, rmSync, mkdirSync, copyFileSync, symlinkSync } from "node:fs";
import { join } from "node:path";
import { tmpdir } from "node:os";
import { createHash } from "node:crypto";
import { spawnSync } from "node:child_process";
import { fileURLToPath } from "node:url";
import { readRecoveryCleanupRecord, recordDirectory } from "./recovery-cleanup-budget-record.mjs";
import { sourceFingerprint, inputFiles, repositoryRoot } from "../../../scripts/recoverable-build.mjs";

const sha = bytes => createHash("sha256").update(bytes).digest("hex");
const schema = JSON.parse(readFileSync(new URL("./recovery-cleanup-budget.schema.json", import.meta.url)));
const scratch = () => process.env.ONEPIPELINE_NODE_SCRATCH_DIR || tmpdir();
const held = (files, bytes) => ({ files, bytes, allocated_bytes: bytes + 4096 });
const close = (wall_ms, examined, more) => ({ wall_ms, examined, removed: examined, pass_ms: wall_ms - 100, more });
function fixture() {
  const root = mkdtempSync(join(scratch(), "recovery-cleanup-reader-"));
  const binary = Buffer.from("the producing executable bytes");
  writeFileSync(join(root, "onevcs"), binary);
  const build = { run_id: sha("invocation"), binary: "onevcs", binary_sha256: sha(binary), source_sha256: sourceFingerprint() };
  const workload = schema["x-workload"];
  const record = {
    version: 1, build, load1: 1,
    stretch: {
      ...workload.stretch, everything: { files: 35, bytes: 17_000_000, allocated_bytes: 17_500_000 },
      git: held(24, 16_900_000), stores: held(3, 60_000), uses: held(8, 9_000),
      written: 480, removed: 456, unnamed: 0, last_read_opened_bytes: 70_000,
      reads_ms: Array.from({ length: workload.stretch.moves }, (_, at) => 900 + at),
    },
    backlog: {
      ...workload.backlog, closes: [close(900, 60_000, true), close(1500, 40_000, false)], empty: close(400, 0, false),
    },
  };
  const invocation = { state: "complete", ...build };
  const save = () => {
    writeFileSync(join(root, "recovery-cleanup.json"), JSON.stringify(record));
    writeFileSync(join(root, "recoverable-invocation.json"), JSON.stringify(invocation));
  };
  save();
  return { root, record, invocation, save };
}

test("reader accepts a completed matching record", () => {
  const f = fixture();
  try { assert.deepEqual(readRecoveryCleanupRecord(f.root), f.record); }
  finally { rmSync(f.root, { recursive: true, force: true }); }
});

const refusals = {
  "a missing record": [f => rmSync(join(f.root, "recovery-cleanup.json")), /ENOENT/],
  "a malformed record": [f => writeFileSync(join(f.root, "recovery-cleanup.json"), "{broken"), /JSON/],
  "a failed producer": [f => { f.invocation.state = "failed"; f.save(); }, /missing or incomplete/],
  "a foreign invocation": [f => { f.invocation.run_id = sha("another invocation"); f.save(); }, /foreign invocation/],
  "stale source inputs": [f => { f.record.build.source_sha256 = f.invocation.source_sha256 = sha("another tree"); f.save(); }, /stale source/],
  "a stale binary": [f => writeFileSync(join(f.root, "onevcs"), "another build"), /current binary/],
  "a foreign format": [f => { f.record.version = 2; f.save(); }, /foreign telemetry/],
  "a smaller stretch": [f => { f.record.stretch.branches = 2; f.save(); }, /foreign workload: stretch branches/],
  "a smaller backlog": [f => { f.record.backlog.older_format = 10; f.save(); }, /foreign workload: backlog older_format/],
  "a missing read": [f => { f.record.stretch.reads_ms.pop(); f.save(); }, /read of the stretch/],
  "parts larger than the whole": [f => { f.record.stretch.everything.bytes = 1; f.save(); }, /less than its parts/],
  "a stretch that stored nothing": [f => { f.record.stretch.git.files = 0; f.save(); }, /stored or reused nothing/],
  "closes that left files": [f => { f.record.backlog.closes.pop(); f.save(); }, /did not drain/],
  "closes that removed too little": [f => { f.record.backlog.closes[0].removed = 5; f.save(); }, /fewer than the backlog/],
  "a close that removed more than it examined": [f => { f.record.backlog.empty.removed = 5; f.save(); }, /incomplete close/],
  "an unknown field": [f => { f.record.passes = 18; f.save(); }, /incomplete telemetry/],
};
for (const [name, [mutate, why]] of Object.entries(refusals)) test(`reader refuses ${name}`, () => {
  const f = fixture();
  try { mutate(f); assert.throws(() => readRecoveryCleanupRecord(f.root), why); }
  finally { rmSync(f.root, { recursive: true, force: true }); }
});

const budgets = {
  "recovery-cache-size-budget.mjs": [17.5, ["6 branches of 20000 paths over 20 base moves", "git/ 16900000 bytes in 24 files",
    "480 entries written and 456 removed", "0 entries no uses record names", "the last read opened 70000 bytes"]],
  "session-close-backlog-time-budget.mjs": [1.5, ["80000 older-format and 20000 current entries of 20000 bytes",
    "close 1: 900 ms (its pass 800 ms, 60000 files examined, 60000 removed)", "an empty cache: 400 ms"]],
};
for (const [name, [value, phrases]] of Object.entries(budgets)) test(`${name} reports its figure through the SDK, and names the producer on refusal`, () => {
  const f = fixture();
  try {
    mkdirSync(join(f.root, "target", "budget-records"), { recursive: true });
    symlinkSync(fileURLToPath(new URL("../../../node_modules", import.meta.url)), join(f.root, "node_modules"), "dir");
    for (const path of inputFiles()) {
      mkdirSync(join(f.root, path, ".."), { recursive: true });
      copyFileSync(join(repositoryRoot, path), join(f.root, path));
    }
    for (const file of ["onevcs", "recovery-cleanup.json", "recoverable-invocation.json"]) {
      copyFileSync(join(f.root, file), join(f.root, "target", "budget-records", file));
    }
    const script = join(f.root, "crates", "onevcs", "scripts", name);
    const result = join(f.root, "result.json");
    const run = (...args) => spawnSync(process.execPath, [script, ...args], { encoding: "utf8", env: { PATH: "", ONEBUDGETSPEC_RESULT: result } });
    const accepted = run();
    assert.equal(accepted.status, 0, accepted.stderr);
    const reported = JSON.parse(readFileSync(result, "utf8"));
    assert.equal(reported.value, value);
    for (const phrase of phrases) assert.ok(reported.detail.includes(phrase), `${phrase}: ${reported.detail}`);
    const misused = run("extra");
    assert.equal(misused.status, 2);
    assert.match(misused.stderr, /expected no arguments, got extra/);
    rmSync(join(f.root, "target", "budget-records", "recovery-cleanup.json"));
    const refused = run();
    assert.equal(refused.status, 1);
    assert.match(refused.stderr, /recovery cleanup telemetry: /);
    assert.match(refused.stderr, /next: run 'just recoverable-journeys'/);
  } finally { rmSync(f.root, { recursive: true, force: true }); }
});

test("the invocation wrapper retracts the record with recovery's when a producer starts or fails", () => {
  const f = fixture();
  try {
    const records = join(f.root, "target", "budget-records");
    mkdirSync(join(f.root, "scripts"));
    mkdirSync(records, { recursive: true });
    const wrapper = join(f.root, "scripts", "recoverable-invocation.mjs");
    copyFileSync(new URL("../../../scripts/recoverable-invocation.mjs", import.meta.url), wrapper);
    const record = join(records, "recovery-cleanup.json");
    const seed = () => copyFileSync(join(f.root, "recovery-cleanup.json"), record);
    const produce = script => spawnSync(process.execPath, [wrapper, process.execPath, "-e", script], { cwd: f.root, encoding: "utf8" });
    const path = "target/budget-records/recovery-cleanup.json";
    seed();
    const started = produce(`process.exit(require('node:fs').existsSync('${path}') ? 2 : 0)`);
    assert.equal(started.status, 0, "the record was retracted before the producer started: " + started.stderr);
    const failed = produce(`require('node:fs').writeFileSync('${path}', '{}'); process.exit(1)`);
    assert.equal(failed.status, 1);
    assert.ok(!existsSync(record), "and after one that failed");
    assert.throws(() => readRecoveryCleanupRecord(records), /incomplete/);
  } finally { rmSync(f.root, { recursive: true, force: true }); }
});

test("each budget describes the workload its producer builds", () => {
  const text = readFileSync(new URL("../budgets.yaml", import.meta.url), "utf8");
  const described = id => text.split(`- id: ${id}\n`)[1].split("\n  #")[0].replace(/\s+/g, " ");
  const { stretch, backlog } = schema["x-workload"];
  const number = n => n.toLocaleString("en-US");
  for (const [id, phrases] of Object.entries({
    "recovery-cache-size": [`${stretch.branches} unfinished branches`, `${number(stretch.paths)} paths`, `the base moves ${stretch.moves} times`],
    "session-close-backlog-time": [`${number(backlog.older_format + backlog.current_format)} entries of about ${backlog.entry_bytes / 1000} KB`,
      `${number(backlog.older_format)} of them in an older format and ${number(backlog.current_format)} current`, `last written ${backlog.age_days} days ago`],
  })) for (const phrase of phrases) assert.ok(described(id).includes(phrase), `${id}: ${phrase}`);
  const directories = /at least (\d+) directories/.exec(described("recovery-cache-size"));
  assert.ok(stretch.directories >= Number(directories[1]), `${stretch.directories} directories`);
});

test("the budgets and their producer are wired where the onevcs project's budgets target reads them", () => {
  const read = path => JSON.parse(readFileSync(new URL(path, import.meta.url)));
  const crate = read("../project.json");
  const producer = read("../tests/recovery-workload/project.json");
  const yaml = readFileSync(new URL("../budgets.yaml", import.meta.url), "utf8");
  for (const prefix of ["recovery-cleanup-budget", "recovery-cache-size-budget", "session-close-backlog-time-budget"]) {
    assert.ok(crate.targets.budgets.inputs.includes(`{projectRoot}/scripts/${prefix}*`), prefix);
    for (const target of ["test", "test-quick"]) {
      assert.ok(producer.targets[target].inputs.includes(`{workspaceRoot}/crates/onevcs/scripts/${prefix}*`), `${target} ${prefix}`);
    }
  }
  for (const target of ["test", "test-quick"]) {
    assert.ok(producer.targets[target].outputs.includes("{workspaceRoot}/target/budget-records/recovery-cleanup.json"), target);
  }
  for (const id of ["recovery-cache-size", "session-close-backlog-time"]) {
    assert.match(yaml, new RegExp(`id: ${id}\\n`));
    assert.ok(yaml.includes(`command: [node, scripts/${id}-budget.mjs]`), id);
  }
});

// Inside a producing invocation the record the journey just wrote is held to the reader.
const invocation = process.env.ONEVCS_RECOVERY_INVOCATION;
const skip = !invocation ? "not inside a producing invocation"
  : process.platform !== "linux" ? "the journey that writes the record runs on Linux only" : false;
test("the record this invocation's journey wrote is one the readers accept", { skip }, () => {
  assert.equal(readRecoveryCleanupRecord(recordDirectory).build.run_id, invocation);
});
