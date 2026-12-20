// Says what the job spent of GitHub's quota, and keeps its records as its own artifact.
import { execFileSync } from "node:child_process";
import { appendFileSync } from "node:fs";
import { store } from "./layout.mjs";
import { recorded } from "./records.mjs";
import { attempt, enter, variable, warn } from "./runner.mjs";

// The client's own wait for a stalled upload is five minutes. No journey waits this one out, as
// it would hold the gate for both of them, and its end is what any failed upload's is.
const UPLOAD_WAIT_MS = 120_000;

/** `onevcs usage report` over the job's store, from when `pre` ran to this moment. */
function summary(root) {
  const [from, onevcs] = [process.env.STATE_from, process.env.STATE_onevcs];
  if (!onevcs || !/^\d+$/.test(from ?? "")) throw new Error("onevcs was not installed when the job began");
  // The range leaves its end out.
  const window = `${from}..${Math.floor(Date.now() / 1000) + 1}`;
  return execFileSync(onevcs, ["usage", "report", "--window", window, "--by", "tool,caller"], {
    encoding: "utf8",
    env: { ...process.env, ONEVCS_USAGE_DIR: root },
    stdio: ["ignore", "pipe", "pipe"],
    timeout: 60_000,
  });
}

function artifactName({ first, last }) {
  const job = ["GITHUB_RUN_ID", "GITHUB_RUN_ATTEMPT", "GITHUB_JOB"].map(variable);
  const instance = process.env.ONEVCS_USAGE_CI_INSTANCE;
  return ["github-usage", first, last, ...job, ...(instance ? [instance] : [])].join("-");
}

async function upload(root, records) {
  const { DefaultArtifactClient } = await import("../dist/artifact.cjs");
  let stalled;
  const deadline = new Promise((_, reject) => {
    stalled = setTimeout(() => reject(new Error(`no answer in ${UPLOAD_WAIT_MS / 1000} s`)), UPLOAD_WAIT_MS);
  });
  const sent = new DefaultArtifactClient().uploadArtifact(artifactName(records), records.files, root);
  await Promise.race([sent, deadline]);
  clearTimeout(stalled);
}

await enter(async () => {
  const root = store();
  const said = await attempt("report the job's GitHub usage", () => summary(root));
  if (said !== undefined) {
    process.stdout.write(said);
    await attempt("write the job's step summary", () =>
      appendFileSync(variable("GITHUB_STEP_SUMMARY"), `~~~~text\n${said}~~~~\n`),
    );
  }
  const records = await attempt("read the job's records", () => recorded(root));
  if (!records) return;
  if (!process.env.ACTIONS_RUNTIME_TOKEN || !process.env.ACTIONS_RESULTS_URL)
    return warn(`skipped the artifact upload: no Actions artifact service is reachable here; the records are in ${root}`);
  await attempt("upload the job's records", () => upload(root, records));
});
