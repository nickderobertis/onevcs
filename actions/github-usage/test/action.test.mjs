// The action over whole jobs: its entry points, its bundled artifact client and this
// branch's onevcs, in a job of two steps each handed a token of its own.
import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { createHash } from "node:crypto";
import { chmodSync, cpSync, mkdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { createServer } from "node:net";
import { join } from "node:path";
import { after, before, test } from "node:test";
import { fileURLToPath } from "node:url";
import { gzipSync } from "node:zlib";
import { COMMAND_FILES, Job, released } from "./job.mjs";
import { unzipped } from "./services.mjs";

const WINDOWS = process.platform === "win32";
const CALLS = 10;
// Fixtures of the two types, of no account.
const PERSONAL = { value: `github_pat_${"1".repeat(22)}_${"a".repeat(59)}`, type: "fine-grained-pat" };
const INSTALLATION = { value: `ghs_${"b".repeat(36)}`, type: "installation" };
// The jobs and names the contract gives, which its own tests hold this copy of them to.
const CONTRACT = JSON.parse(readFileSync(new URL("../../../crates/onevcs/tests/fixtures/usage-ci-job.json", import.meta.url), "utf8"));
const documented = (wanted) => {
  const { instance, ...contexts } = CONTRACT.instances.find(wanted);
  return { contexts, instance };
};
const { contexts: CHECK_RUN, instance: BY_CHECK_RUN } = documented(({ job, matrix }) => job.check_run_id && matrix);
const { contexts: NO_CHECK_RUN, instance: BY_PLACE } = documented(({ job, matrix }) => !job.check_run_id && matrix);
const { contexts: NO_MATRIX } = documented(({ instance }) => instance === "");

const sha256 = (text) => createHash("sha256").update(text).digest("hex");
const credential = ({ value, type }) => ({ fingerprint: sha256(value).slice(0, 8), type });

let release;
/** What the action added to each case's requests, which the budget reads. */
const cases = [];

before(() => {
  release = released();
});
after(() => {
  release?.drop();
  const kept = new URL("../../../target/budget-records/", import.meta.url);
  mkdirSync(kept, { recursive: true });
  writeFileSync(new URL("usage-action.json", kept), `${JSON.stringify({ cases }, null, 2)}\n`);
});

/** Runs `name` as one whole job, has `check` look at it, and holds it to what every job owes. */
async function whole(name, { calls = CALLS, status = "success", apart = 0, beforePost, check, ...options }) {
  const job = await Job.begin(release, options);
  try {
    const pre = await job.pre();
    assert.ok(pre, "the runner runs pre as the job begins");
    const main = await job.main();
    assert.deepEqual([main.code, main.output], [0, ""]);
    const added = job.added;
    const began = Date.now();
    if (calls > 0) {
      await job.step({ named: "first", token: PERSONAL.value, shell: "bash", times: calls, at: began });
      const shell = WINDOWS ? "pwsh" : "bash";
      await job.step({ named: "second", token: INSTALLATION.value, shell, times: calls, at: began + apart, fails: status === "failure" });
    }
    await new Promise((passed) => setTimeout(passed, Math.max(0, began + apart - Date.now())));
    const kept = job.kept();
    await beforePost?.(job);
    const post = await job.post(status);
    assert.ok(post, "the runner runs post whatever became of the job");

    assert.deepEqual([pre.code, post.code], [0, 0], job.printed);
    await check({ job, pre, post, added, kept, records: job.records() });

    assert.deepEqual(job.services.asked.elsewhere, [], "no git remote, nor any host but the services, is sent a request");
    const held = [job.printed, job.summary(), ...Object.values(job.kept())];
    for (const { archive } of job.services.artifacts) held.push(...Object.values(unzipped(archive ?? Buffer.alloc(22))));
    for (const { value } of [PERSONAL, INSTALLATION])
      assert.ok(!held.some((text) => text.includes(value)), "no token's value is written anywhere");
    cases.push({ case: name, calls: 2 * calls, added: job.addedRequests(2 * calls) });
  } finally {
    await job.end();
  }
}

/** Holds the records to the calls of both steps, as made by the job instance `instance`. */
function holdsBothSteps(records, instance, job = "build") {
  assert.equal(records.length, 2 * CALLS);
  const ci = { repository: "acme/alpha", workflow: "CI", job, run_id: "77", run_attempt: "2", instance };
  for (const [from, token] of [[0, PERSONAL], [CALLS, INSTALLATION]])
    for (const record of records.slice(from, from + CALLS)) {
      assert.equal(record.tool, "onevcs-gh");
      const { runner_os: system, ...named } = record.ci;
      assert.deepEqual(named, ci);
      assert.ok(["Linux", "macOS", "Windows"].includes(system));
      assert.deepEqual(record.credential, credential(token));
    }
}

/** Holds what `post` printed to the report over the store, between the two entry points. */
async function holdsTheReport({ job, post }, records, [began, ended]) {
  const [, from, to] = /^GitHub usage · window (\d+)\.\.(\d+)$/m.exec(post.output) ?? assert.fail(post.output);
  assert.ok(began[0] <= from && from <= began[1], "the window begins when pre ran");
  // The range leaves its end out, so it names the second after.
  assert.ok(ended[0] < to && to <= ended[1] + 1, "the window ends when post ran");
  const report = await job.report(`${from}..${to}`);
  assert.ok(post.output.startsWith(report), post.output);
  assert.equal(job.summary(), `~~~~text\n${report}~~~~\n`);
  for (const token of records.length ? [PERSONAL, INSTALLATION] : []) {
    const { fingerprint, type } = credential(token);
    const { tool, caller } = records.find((record) => record.credential.fingerprint === fingerprint);
    const section = report.slice(report.indexOf(`token ${fingerprint} (${type})`)).split("───")[0];
    assert.match(section, new RegExp(`Recorded calls: ${CALLS}\\n`));
    assert.match(section, new RegExp(`^  ${tool} +${caller.replaceAll(".", "\\.")} +${CALLS} 100\\.0%$`, "m"));
  }
}

/** Holds the one uploaded artifact to the store's files, under the name the contract gives. */
function holdsTheArtifact({ job, kept, records }, instance) {
  const [artifact, ...others] = job.services.artifacts;
  assert.deepEqual(others, []);
  const seconds = records.map(({ at }) => Math.floor(Date.parse(at) / 1000));
  const span = [Math.min(...seconds), Math.max(...seconds)];
  assert.equal(artifact.created.name, artifactName(span, instance));
  assert.equal(artifact.authorization, `Bearer ${job.runtimeToken}`);
  assert.equal(artifact.created.workflow_run_backend_id, "workflow-run-backend");
  assert.equal(artifact.created.expires_at, undefined, "the repository's own retention holds");
  assert.equal(artifact.finalized.name, artifact.created.name);
  assert.equal(artifact.finalized.hash, `sha256:${sha256(artifact.archive)}`);
  const files = Object.entries(unzipped(artifact.archive)).filter(([name]) => !name.endsWith("/"));
  assert.ok(files.length > 0);
  assert.deepEqual(Object.fromEntries(files), kept);
  return span;
}

/** The contract's name for the artifact of `instance` of the job `build`. */
function artifactName([first, last], instance) {
  const values = { first, last, run_id: "77", run_attempt: "2", job: "build", instance };
  return CONTRACT.artifact_name
    .replace(/\[(.*)\]$/, instance ? "$1" : "")
    .replace(/<(\w+)>/g, (_, name) => String(values[name]));
}

const second = () => Math.floor(Date.now() / 1000);

test("a job's calls are recorded, summarised and kept as its own artifact", async () => {
  const began = [second()];
  await whole("the job succeeds", {
    contexts: CHECK_RUN,
    apart: 1200,
    async check(ran) {
      const { job, pre, post, added, records } = ran;
      assert.deepEqual([...pre.warnings, ...post.warnings], []);
      assert.deepEqual(added.env, { ONEVCS_USAGE_DIR: job.store, ONEVCS_USAGE_CI_INSTANCE: BY_CHECK_RUN });
      assert.deepEqual(added.path, [join(job.temp, "github-usage-tools", "shim")]);
      holdsBothSteps(records, BY_CHECK_RUN);
      const [first, last] = holdsTheArtifact(ran, BY_CHECK_RUN);
      assert.ok(first < last);
      assert.deepEqual(job.kept(), ran.kept, "the upload changes no record");
      await holdsTheReport(ran, records, [[began[0], first], [last, second()]]);
    },
  });
});

test("a job that failed keeps its records as one that succeeded does", async () => {
  const began = second();
  await whole("the job fails", {
    contexts: NO_CHECK_RUN,
    status: "failure",
    async check(ran) {
      assert.deepEqual([...ran.pre.warnings, ...ran.post.warnings], []);
      holdsBothSteps(ran.records, BY_PLACE);
      const [first, last] = holdsTheArtifact(ran, BY_PLACE);
      await holdsTheReport(ran, ran.records, [[began, first], [last, second()]]);
    },
  });
});

test("a job that made no call says so and uploads nothing", async () => {
  const began = second();
  await whole("the job makes no call", {
    contexts: CHECK_RUN,
    calls: 0,
    async check(ran) {
      assert.deepEqual([...ran.pre.warnings, ...ran.post.warnings], []);
      assert.match(ran.job.summary(), /recorded no GitHub call/);
      await holdsTheReport(ran, [], [[began, second()], [began, second()]]);
      assert.deepEqual(ran.job.services.asked.artifacts, []);
    },
  });
});

test("with no artifact service the records stay where they are", async () => {
  const began = second();
  await whole("there is no artifact service", {
    contexts: NO_MATRIX,
    hasArtifacts: false,
    async check(ran) {
      const { job, post, kept, records, added } = ran;
      assert.equal(added.env.ONEVCS_USAGE_CI_INSTANCE, "");
      holdsBothSteps(records, "");
      assert.equal(post.warnings.length, 1);
      assert.match(post.warnings[0], /skipped the artifact upload: no Actions artifact service is reachable/);
      assert.deepEqual(job.services.asked.artifacts, []);
      assert.deepEqual(job.kept(), kept);
      await holdsTheReport(ran, records, [[began, second()], [began, second()]]);
    },
  });
});

/** Holds `warnings` to one naming `operation` among them. */
function names(warnings, operation) {
  assert.ok(warnings.some((line) => line.startsWith(`::warning::github-usage: could not ${operation}: `)), `${operation}: ${warnings}`);
}

test("a runner directory nothing can be written to costs the job its records alone", async () => {
  await whole("the install has no directory", {
    contexts: CHECK_RUN,
    unwritable: true,
    check({ pre, post, added, records }) {
      names(pre.warnings, "make the install's directory");
      names(post.warnings, "report the job's GitHub usage");
      assert.deepEqual([added.path, records], [[], []]);
    },
  });
});

test("a download the registry refuses costs the job its records alone", async () => {
  await whole("the download is refused", {
    contexts: CHECK_RUN,
    breaks: () => ({ status: 403, content: { error: "refused" } }),
    check({ job, pre, post, added, records }) {
      assert.equal(pre.warnings.length, 1);
      names(pre.warnings, "download onevcs-cli");
      names(post.warnings, "report the job's GitHub usage");
      assert.deepEqual([added.path, records], [[], []]);
      assert.deepEqual(job.services.asked.artifacts, []);
    },
  });
});

test("records that cannot be read are named and not uploaded", async () => {
  await whole("the summary's store cannot be read", {
    contexts: CHECK_RUN,
    beforePost(job) {
      const records = join(job.store, "records");
      rmSync(records, { recursive: true });
      writeFileSync(records, "");
    },
    check({ job, post }) {
      names(post.warnings, "read the job's records");
      assert.deepEqual(job.services.asked.artifacts, []);
    },
  });
});

/** An address of this machine that nothing answers at. */
async function unanswered() {
  const closed = createServer();
  await new Promise((listening) => closed.listen(0, "127.0.0.1", listening));
  const { port } = closed.address();
  await new Promise((stopped) => closed.close(stopped));
  return `http://127.0.0.1:${port}/`;
}

test("an artifact service that does not answer leaves the records where they are", async () => {
  const nowhere = await unanswered();
  await whole("the artifact service is unreachable", {
    contexts: CHECK_RUN,
    beforePost(job) {
      job.resultsUrl = nowhere;
    },
    check({ job, post, kept, records }) {
      assert.equal(post.warnings.length, 1);
      names(post.warnings, "upload the job's records");
      holdsBothSteps(records, BY_CHECK_RUN);
      assert.deepEqual(job.kept(), kept);
    },
  });
});

/** A job of its own for `look`, outside the whole ones above. */
async function partly(options, look) {
  const job = await Job.begin(release, { contexts: CHECK_RUN, ...options });
  try {
    await look(job);
  } finally {
    await job.end();
  }
}

/** Runs `entry`, which has to succeed with the one warning that names `operation`, and `why`. */
async function warns(entry, operation, why = "") {
  const { code, warnings } = await entry;
  assert.equal(code, 0);
  assert.equal(warnings.length, 1, `${warnings}`);
  names(warnings, operation);
  assert.ok(warnings[0].includes(why), warnings[0]);
}

test("pre and post run whatever the job has come to", async () => {
  for (const status of ["success", "failure", "cancelled"])
    await partly({}, async (job) => {
      assert.deepEqual((await job.pre(status))?.warnings, [], `pre, ${status}`);
      assert.deepEqual((await job.post(status))?.warnings, [], `post, ${status}`);
    });
});

for (const { instance, ...contexts } of CONTRACT.instances)
  test(`the instance key of ${JSON.stringify(contexts)} is the contract's`, () =>
    partly({ contexts }, async (job) => {
      assert.deepEqual((await job.pre()).warnings, []);
      assert.equal(job.added.env.ONEVCS_USAGE_CI_INSTANCE, instance);
    }));

// What each entry point cannot do without a variable, in the order it says so.
for (const [name, before, after] of [
  ["RUNNER_TEMP", ["name the job's store", "make the install's directory"], ["finish"]],
  ["GITHUB_STATE", ["keep when the job began", "keep where onevcs is"], ["report the job's GitHub usage"]],
  ["GITHUB_ENV", ["name the job's store", "tell which instance of the job this is"], []],
  ["GITHUB_PATH", ["install the gh shim"], []],
  ["GITHUB_STEP_SUMMARY", [], ["write the job's step summary"]],
  ["GITHUB_RUN_ID", [], ["upload the job's records"]],
  ["GITHUB_RUN_ATTEMPT", [], ["upload the job's records"]],
  ["GITHUB_JOB", [], ["upload the job's records"]],
])
  test(`a runner that sets no ${name} is told what that cost and goes on`, () =>
    partly({ without: [name] }, async (job) => {
      const missing = (operations) => operations.map((operation) => `::warning::github-usage: could not ${operation}: ${name} is not set`);
      const pre = await job.pre();
      assert.deepEqual([pre.code, pre.warnings], [0, missing(before)]);
      const day = join(job.store, "records", "2026-12-18");
      mkdirSync(day, { recursive: true });
      writeFileSync(join(day, "20.jsonl"), line("2026-12-18T20:00:00.100Z"));
      const post = await job.post("success");
      assert.equal(post.code, 0);
      // Without the state there is no onevcs to report with, which is what it says.
      if (name === "GITHUB_STATE") names(post.warnings, after[0]);
      else assert.deepEqual(post.warnings, missing(after));
      const uploads = !["finish", "upload the job's records"].includes(after[0]);
      assert.equal(job.services.artifacts.length, Number(uploads));
    }));

for (const [what, manifest] of [
  ["states no version", '[package]\nname = "onevcs"\n'],
  ["is not there", undefined],
])
  test(`an action whose manifest ${what} installs nothing, and the job's own store is still named`, () =>
    partly({}, async (job) => {
      const repository = join(job.root, "repository");
      job.action = join(repository, "actions/github-usage");
      cpSync(new URL("../src", import.meta.url), join(job.action, "src"), { recursive: true });
      mkdirSync(join(repository, "crates/onevcs"), { recursive: true });
      if (manifest) writeFileSync(join(repository, "crates/onevcs/Cargo.toml"), manifest);
      await warns(job.pre(), "download onevcs-cli", manifest ? "crates/onevcs/Cargo.toml states no version" : "ENOENT");
      assert.deepEqual(job.added, { env: { ONEVCS_USAGE_DIR: job.store, ONEVCS_USAGE_CI_INSTANCE: BY_CHECK_RUN }, path: [] });
      assert.deepEqual(job.services.asked.registry, []);
      await warns(job.post("success"), "report the job's GitHub usage", "onevcs was not installed");
    }));

test("a registry that does not answer is named with why", async () => {
  const nowhere = await unanswered();
  await partly({ registry: () => ({ NPM_CONFIG_REGISTRY: nowhere }) }, async (job) => {
    await warns(job.pre(), "download onevcs-cli", "ECONNREFUSED");
    assert.equal(job.added.env.ONEVCS_USAGE_DIR, job.store);
  });
});

for (const part of ["runtimeToken", "resultsUrl"])
  test(`an artifact service with no ${part} is not one to upload to`, () =>
    partly({}, async (job) => {
      await job.pre();
      await job.step({ named: "first", token: PERSONAL.value, shell: "bash", times: 1, at: Date.now() });
      job[part] = undefined;
      const { code, warnings } = await job.post("success");
      assert.equal(code, 0);
      assert.equal(warnings.length, 1);
      assert.match(warnings[0], /skipped the artifact upload: no Actions artifact service is reachable/);
      assert.deepEqual(job.services.asked.artifacts, []);
      assert.equal(job.records().length, 1);
    }));

for (const [what, path, broken] of [
  ["metadata that is not JSON", /onevcs-cli/, { content: "<html>" }],
  ["metadata naming no package", /onevcs-cli/, { content: { dist: {} } }],
  ["a package it will not serve", /tgz$/, { status: 404, content: {} }],
  ["a package that is not the one published", /tgz$/, { content: gzipSync("another") }],
])
  test(`a registry answering with ${what} is named as a failed download`, () =>
    partly({ breaks: (asked) => (path.test(asked) ? broken : undefined) }, async (job) => {
      await warns(job.pre(), "download onevcs-cli");
      assert.equal(job.added.env.ONEVCS_USAGE_DIR, job.store, "onevcs's own calls are kept all the same");
      assert.deepEqual(job.added.path, []);
    }));

for (const [what, packed] of [
  ["is not compressed", Buffer.from("no archive")],
  ["holds no onevcs", gzipSync(Buffer.alloc(1024))],
  ["ends inside onevcs", null],
])
  test(`a published package that ${what} is named as a failed download`, () => {
    const name = `package/bin/onevcs${WINDOWS ? ".exe" : ""}`;
    const cut = Buffer.alloc(1024);
    cut.write(name, 0);
    cut.write("00000004000", 124);
    const published = { ...release, packed: packed ?? gzipSync(cut) };
    return partly({ published }, async (job) => {
      await warns(job.pre(), "download onevcs-cli");
      assert.deepEqual(job.added.path, []);
    });
  });

test("a gh already where the shim goes is left alone, and the job still gets its summary", () =>
  partly({}, async (job) => {
    const shim = join(job.temp, "github-usage-tools", "shim");
    mkdirSync(shim, { recursive: true });
    writeFileSync(join(shim, "gh"), "somebody's");
    await warns(job.pre(), "install the gh shim");
    assert.equal(readFileSync(join(shim, "gh"), "utf8"), "somebody's");
    assert.deepEqual(job.added.path, []);
    assert.deepEqual((await job.post("success")).warnings, []);
    assert.match(job.summary(), /recorded no GitHub call/);
  }));

for (const [what, contexts] of [
  ["with no index", { ...NO_CHECK_RUN, strategy: {} }],
  ["that is no object", { ...NO_CHECK_RUN, matrix: ["linux"] }],
])
  test(`a matrix ${what} costs the job its instance key alone`, () =>
    partly({ contexts }, async (job) => {
      await warns(job.pre(), "tell which instance of the job this is");
      assert.deepEqual(job.added.env, { ONEVCS_USAGE_DIR: job.store });
      assert.equal(job.added.path.length, 1);
    }));

test("command files that take nothing are each named, and nothing that can go on stops", () =>
  partly({}, async (job) => {
    for (const name of COMMAND_FILES) chmodSync(join(job.root, name), 0o444);
    const pre = await job.pre();
    assert.equal(pre.code, 0);
    const operations = ["keep when the job began", "name the job's store", "tell which instance of the job this is", "keep where onevcs is", "install the gh shim"];
    assert.equal(pre.warnings.length, operations.length, `${pre.warnings}`);
    for (const operation of operations) names(pre.warnings, operation);
    await warns(job.post("success"), "report the job's GitHub usage");
  }));

const line = (at) => `${JSON.stringify({ at })}\n`;

test("a summary that cannot be written costs the job no record, compressed or damaged ones included", () =>
  partly({}, async (job) => {
    await job.pre();
    const day = join(job.store, "records", "2026-12-18");
    mkdirSync(day, { recursive: true });
    writeFileSync(join(day, "19.jsonl.gz"), gzipSync(line("2026-12-18T19:00:07.900Z")));
    writeFileSync(join(day, "20.jsonl"), `{"at\n${line("2026-12-18T20:00:00.100Z")}{}\n`);
    // Each of these is a date to Date.parse, and none is a record's.
    const undated = [1, [2027, 1, 1], "2027", "2026-02-30T00:00:00.000Z"];
    writeFileSync(join(day, "21.jsonl"), undated.map(line).join(""));
    chmodSync(join(job.root, "STEP_SUMMARY"), 0o444);
    const kept = job.kept();
    await warns(job.post("success"), "write the job's step summary");
    const [{ created, archive }] = job.services.artifacts;
    const [first, last] = ["2026-12-18T19:00:07Z", "2026-12-18T20:00:00Z"].map((at) => Date.parse(at) / 1000);
    assert.equal(created.name, artifactName([first, last], BY_CHECK_RUN));
    assert.deepEqual({ ...unzipped(archive) }, kept);
  }));

test("a report that cannot be made costs the job no record", () =>
  partly({}, async (job) => {
    await job.pre();
    await job.step({ named: "first", token: PERSONAL.value, shell: "bash", times: 1, at: Date.now() });
    const kept = job.kept();
    // Windows can hold the onevcs.exe the step ran for a moment after it exits.
    rmSync(join(job.temp, "github-usage-tools"), { recursive: true, maxRetries: 10, retryDelay: 100 });
    await warns(job.post("success"), "report the job's GitHub usage");
    assert.equal(job.summary(), "");
    assert.equal(job.records().length, 1);
    assert.deepEqual({ ...unzipped(job.services.artifacts[0].archive) }, kept);
  }));

for (const [what, name, content] of [
  ["none of which says when its call was made", "20.jsonl", "{}\n"],
  ["that are a damaged archive", "19.jsonl.gz", "no archive"],
])
  test(`records ${what} are named and not uploaded`, () =>
    partly({}, async (job) => {
      await job.pre();
      const day = join(job.store, "records", "2026-12-18");
      mkdirSync(day, { recursive: true });
      writeFileSync(join(day, name), content);
      await warns(job.post("success"), "read the job's records");
      assert.deepEqual(job.services.asked.artifacts, []);
    }));

test("a job with no matrix names its artifact without an instance", () =>
  partly({ contexts: NO_MATRIX }, async (job) => {
    assert.deepEqual((await job.pre()).warnings, []);
    await job.step({ named: "first", token: PERSONAL.value, shell: "bash", times: 1, at: Date.now() });
    const kept = job.kept();
    assert.deepEqual((await job.post("success")).warnings, []);
    const records = job.records();
    assert.deepEqual(records.map(({ ci }) => ci.instance), [""]);
    holdsTheArtifact({ job, kept, records }, "");
  }));

for (const [what, registry, host] of [
  ["npm's own registry where the job names none", () => ({}), "registry.npmjs.org"],
  ["a mirror named as npm names its settings", (origin) => ({ npm_config_registry: `${origin}/npm` }), "127.0.0.1"],
])
  test(`onevcs is downloaded from ${what}`, () =>
    partly({ registry }, async (job) => {
      assert.deepEqual((await job.pre()).warnings, []);
      assert.equal(job.added.path.length, 1);
      const metadata = `onevcs-cli-${process.platform}-${process.arch}/${release.version}`;
      const { hostname } = new URL(job.services.origin);
      assert.deepEqual(job.services.asked.registry, [`${host} GET /npm/${metadata}`, `${hostname} GET /npm/package.tgz`]);
      assert.deepEqual(job.services.asked.elsewhere, []);
    }));

test("a store with nothing in it is uploaded no more than one that is not there", () =>
  partly({}, async (job) => {
    await job.pre();
    mkdirSync(join(job.store, "records"), { recursive: true });
    assert.deepEqual((await job.post("success")).warnings, []);
    assert.deepEqual(job.services.asked.artifacts, []);
  }));

test("a binary that cannot be written is named as a failed download", () =>
  partly({}, async (job) => {
    mkdirSync(join(job.temp, "github-usage-tools", WINDOWS ? "onevcs.exe" : "onevcs"), { recursive: true });
    await warns(job.pre(), "download onevcs-cli");
    assert.deepEqual(job.added.path, []);
  }));

test("a runner directory of two lines sets no variable of its own", () =>
  partly({ unwritable: true }, async (job) => {
    const file = join(job.root, "ENV");
    const env = { ...process.env, GITHUB_ENV: file, GITHUB_STATE: file, INPUT_MATRIX: "null", RUNNER_TEMP: `${job.temp}/a\nOTHER=1` };
    const pre = new URL("../src/pre.mjs", import.meta.url);
    const ended = spawnSync(process.execPath, [fileURLToPath(pre)], { encoding: "utf8", env });
    assert.equal(ended.status, 0);
    names(ended.stdout.split("\n"), "name the job's store");
    const told = readFileSync(file, "utf8");
    assert.match(told, /^ONEVCS_USAGE_CI_INSTANCE=$/m);
    assert.doesNotMatch(told, /OTHER/);
  }));

for (const [what, stray] of [
  ["a rejection", (error) => `Promise.reject(${error})`],
  ["an error", (error) => `setImmediate(() => { throw ${error}; })`],
])
  test(`${what} nothing waits for is a warning and an exit of 0`, () => {
    const runner = new URL("../src/runner.mjs", import.meta.url).href;
    const entry = `import { enter } from ${JSON.stringify(runner)};
      await enter(() => { ${stray('new Error("a stray 100%\\nof it")')}; return new Promise(() => setTimeout(() => {}, 60_000)); });`;
    const ended = spawnSync(process.execPath, ["--input-type=module", "--eval", entry], { encoding: "utf8", timeout: 30_000 });
    assert.equal(ended.stdout, "::warning::github-usage: could not finish: a stray 100%25%0Aof it\n");
    assert.equal(ended.status, 0);
  });
