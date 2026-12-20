// One CI job run as a runner runs it: the action's entry points and the job's own steps,
// each told what the one before it wrote to the runner's command files.
//
// llmlint: ignore-file[e2e_not_mocked] GitHub's API, the npm registry and the Actions artifact
// service are outside this machine and the gate is offline, so they and the `gh` behind the
// shim stand in here; onevcs, its shim, its package and its records are the branch's own.
import { execFileSync, spawn } from "node:child_process";
import { chmodSync, copyFileSync, existsSync, mkdirSync, mkdtempSync, readFileSync, readdirSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { delimiter, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { Evaluator, Lexer, Parser, data } from "@actions/expressions";
import YAML from "yaml";
import { services } from "./services.mjs";

const ACTION = fileURLToPath(new URL("..", import.meta.url));
const ROOT = resolve(ACTION, "../..");
const WINDOWS = process.platform === "win32";
const action = YAML.parse(readFileSync(join(ACTION, "action.yml"), "utf8"));
/** What the runner reads after each step, by the last part of the variable that names it. */
export const COMMAND_FILES = ["PATH", "ENV", "STATE", "STEP_SUMMARY"];
const REQUESTED = "GET /repos/acme/alpha/pulls?state=closed&per_page=1&head=acme:nope";

// The runner's own variables and this host's credentials stay out of the job.
const OTHERS = /^(GITHUB_|RUNNER_|ACTIONS_|INPUT_|STATE_|ONEVCS_|GH_|CLAUDE_|CODEX_|NPM_CONFIG_|NODE_|DEBUG$|CI$|PATH$|.*_PROXY$)/i;

/** What GitHub's own expression evaluator makes of `source` in a job that ended as `status`. */
function evaluated(source, contexts, status = "success") {
  const states = { always: true, cancelled: status === "cancelled", failure: status === "failure", success: status === "success" };
  const functions = Object.keys(states).map((name) => ({ name, minArgs: 0, maxArgs: 0 }));
  const body = source.replace(/^\$\{\{|\}\}$/g, "");
  const tree = new Parser(new Lexer(body).lex().tokens, Object.keys(contexts), functions).parse();
  const called = functions.map((one) => [one.name, { ...one, call: () => new data.BooleanData(states[one.name]) }]);
  return new Evaluator(tree, JSON.parse(JSON.stringify(contexts), data.reviver), new Map(called)).evaluate();
}

/** Whether the runner runs the entry point of `condition` in a job that stands at `status`. */
const runs = (condition, contexts, status) => evaluated(condition, contexts, status).value;

/** This branch's onevcs, packed as the release packs and publishes it. */
export function released() {
  const binary = process.env.ONEVCS_USAGE_ACTION_BINARY;
  if (!binary) throw new Error("ONEVCS_USAGE_ACTION_BINARY names no onevcs; run 'just nx run onevcs-usage-action:test'");
  const target = {
    "darwin-arm64": "aarch64-apple-darwin",
    "linux-arm64": "aarch64-unknown-linux-gnu",
    "linux-x64": "x86_64-unknown-linux-gnu",
    "win32-x64": "x86_64-pc-windows-msvc",
  }[`${process.platform}-${process.arch}`];
  const out = mkdtempSync(join(tmpdir(), "usage-action-release-"));
  const built = execFileSync(
    process.execPath,
    [join(ROOT, "crates/onevcs/release/npm-build.mjs"), "platform", "--target", target, "--binary", resolve(ROOT, binary), "--out", out],
    { encoding: "utf8" },
  ).trim();
  // npm is a .cmd on Windows, which only a shell starts.
  execFileSync("npm", ["pack", "--silent", "--pack-destination", ".."], { cwd: built, shell: WINDOWS });
  const { name, version } = JSON.parse(readFileSync(join(built, "package.json"), "utf8"));
  const packed = readFileSync(join(out, `${name}-${version}.tgz`));
  const gh = join(out, WINDOWS ? "gh.exe" : "gh");
  const source = join(ROOT, "crates/onevcs/tests/e2e/programs/gh_debug.rs");
  execFileSync("rustc", ["--edition", "2021", "-C", "debuginfo=0", "-o", gh, source]);
  return { name, version, packed, gh, binary: resolve(ROOT, binary), drop: () => rmSync(out, { recursive: true, force: true }) };
}

/** What real gh printed of one request (`tests/fixtures/gh-debug/`), as if sent at `at`. */
function shown(at) {
  const second = Math.floor(at / 1000);
  return readFileSync(join(ROOT, "crates/onevcs/tests/fixtures/gh-debug/rest-query.txt"), "utf8")
    .replace("{at}", `${new Date(at).toISOString().replace("T", " ").replace("Z", "")} +0000 UTC m=+0.1`)
    .replace("{date}", new Date(at).toUTCString())
    .replace("{reset}", String(second + 1800));
}

export class Job {
  #state = {};
  #env;
  #path = [];
  #seen = { github: 0, gh: 0 };
  /** Everything any entry point or step printed. */
  printed = "";
  /** The requests GitHub's API and gh were sent, by the phase that sent them. */
  requests = { pre: [], main: [], steps: [], post: [], checks: [] };
  /** Where the action is, which the runner unpacks the whole repository around. */
  action = ACTION;

  static async begin(release, { contexts, job = "build", breaks = () => undefined, hasArtifacts = true, published = release, registry = (origin) => ({ NPM_CONFIG_REGISTRY: `${origin}/npm/` }), unwritable = false, without = [] }) {
    const made = new Job();
    const root = mkdtempSync(join(tmpdir(), "usage-action-job-"));
    made.root = root;
    made.contexts = contexts;
    made.release = release;
    made.services = await services(published, breaks);
    for (const name of ["home", "work", "gh/bin", "gh/answers"]) mkdirSync(join(root, name), { recursive: true });
    made.gh = join(root, "gh");
    copyFileSync(release.gh, join(made.gh, "bin", WINDOWS ? "gh.exe" : "gh"));
    made.temp = join(root, "temp");
    // Nothing can be made under a file, whoever runs this and on whatever system.
    if (unwritable) writeFileSync(made.temp, "");
    else mkdirSync(made.temp);
    made.store = join(made.temp, "github-usage");
    for (const name of COMMAND_FILES) writeFileSync(join(root, name), "");
    writeFileSync(join(root, "npm.pem"), made.services.certificate);
    const { origin } = made.services;
    const kept = Object.entries(process.env).filter(([name]) => !OTHERS.test(name));
    made.#env = {
      ...Object.fromEntries(kept),
      HOME: join(root, "home"),
      USERPROFILE: join(root, "home"),
      GIT_CONFIG_GLOBAL: join(root, "gitconfig"),
      GIT_TERMINAL_PROMPT: "0",
      GITHUB_ACTIONS: "true",
      GITHUB_API_URL: `${origin}/api/v3`,
      GITHUB_GRAPHQL_URL: `${origin}/api/graphql`,
      GITHUB_SERVER_URL: "https://github.com",
      GITHUB_ENV: join(root, "ENV"),
      GITHUB_PATH: join(root, "PATH"),
      GITHUB_STATE: join(root, "STATE"),
      GITHUB_STEP_SUMMARY: join(root, "STEP_SUMMARY"),
      GITHUB_REPOSITORY: "acme/alpha",
      GITHUB_WORKFLOW: "CI",
      GITHUB_JOB: job,
      GITHUB_RUN_ID: "77",
      GITHUB_RUN_ATTEMPT: "2",
      GITHUB_WORKSPACE: join(root, "work"),
      RUNNER_OS: { darwin: "macOS", win32: "Windows" }[process.platform] ?? "Linux",
      RUNNER_TEMP: made.temp,
      ...registry(origin),
      NODE_EXTRA_CA_CERTS: join(root, "npm.pem"),
      // Every request to a host that is not one of these services ends at them too.
      NODE_USE_ENV_PROXY: "1",
      // Node 22 announces that variable as experimental at every start.
      NODE_NO_WARNINGS: "1",
      ...Object.fromEntries(["HTTP_PROXY", "HTTPS_PROXY", "http_proxy", "https_proxy"].map((name) => [name, origin])),
      NO_PROXY: "127.0.0.1",
      no_proxy: "127.0.0.1",
    };
    if (hasArtifacts) {
      const claims = { scp: "Actions.Results:workflow-run-backend:job-run-backend" };
      made.runtimeToken = ["{}", JSON.stringify(claims), "signed"].map((part) => Buffer.from(part).toString("base64url")).join(".");
      made.resultsUrl = `${origin}/`;
    }
    // Any of them may be absent: a runner states what it has.
    for (const name of without) delete made.#env[name];
    // A checkout like any job's, whose remote is GitHub's, ssh included.
    writeFileSync(join(root, "gitconfig"), '[url "https://github.com/"]\n\tinsteadOf = git@github.com:\n\tinsteadOf = ssh://git@github.com/\n');
    execFileSync("git", ["init", "--quiet", join(root, "work")]);
    execFileSync("git", ["-C", join(root, "work"), "remote", "add", "origin", "https://github.com/acme/alpha.git"]);
    return made;
  }

  /** Runs an entry point as the runner does, and answers what it printed. */
  async #enter(phase, script) {
    const defaults = Object.entries(action.inputs).map(([name, { default: source }]) => [
      `INPUT_${name.toUpperCase()}`,
      evaluated(source, this.contexts).coerceString(),
    ]);
    const { code, output } = await this.#run(phase, process.execPath, [join(this.action, script)], {
      ...Object.fromEntries(defaults),
      ...Object.fromEntries(Object.entries(this.#state).map(([name, value]) => [`STATE_${name}`, value])),
      ...(this.runtimeToken && { ACTIONS_RUNTIME_TOKEN: this.runtimeToken }),
      ...(this.resultsUrl && { ACTIONS_RESULTS_URL: this.resultsUrl }),
    });
    return { code, output, warnings: output.split("\n").filter((line) => line.startsWith("::warning::")) };
  }

  /** Runs `pre` where its own condition has the runner run it. */
  async pre(status = "success") {
    if (!runs(action.runs["pre-if"], this.contexts, status)) return undefined;
    return this.#enter("pre", action.runs.pre);
  }

  /** Runs `main`, which has no condition but the step's. */
  main() {
    return this.#enter("main", action.runs.main);
  }

  /** Runs `post` where its own condition has the runner run it. */
  async post(status) {
    if (!runs(action.runs["post-if"], this.contexts, status)) return undefined;
    return this.#enter("post", action.runs.post);
  }

  /** A step handed `token` that calls gh `times` times, the first of them sent at `at`. */
  async step({ named, token, shell, times, at, fails = false }) {
    const answer = join(this.gh, "answers", named);
    mkdirSync(answer);
    writeFileSync(join(answer, "match"), named);
    writeFileSync(join(answer, "debug"), shown(at));
    const call = `gh api repos/acme/alpha/${named}`;
    const [program, ...args] =
      shell === "pwsh"
        ? ["pwsh", "-NoProfile", "-Command", `1..${times} | % { ${call} }; exit ${Number(fails)}`]
        : ["bash", "-c", `for n in $(seq ${times}); do ${call} || exit 9; done; exit ${Number(fails)}`];
    const { code, output } = await this.#run("steps", program, args, { GH_TOKEN: token });
    if (code !== Number(fails)) throw new Error(`the step ended ${code}: ${output}`);
  }

  async #run(phase, program, args, extra) {
    const path = [...this.#path, join(this.gh, "bin"), process.env.PATH].join(delimiter);
    const child = spawn(program, args, { cwd: join(this.root, "work"), env: { ...this.#env, ...extra, PATH: path } });
    let output = "";
    for (const stream of [child.stdout, child.stderr]) stream.setEncoding("utf8").on("data", (text) => (output += text));
    child.stdin.end();
    const code = await new Promise((ended, failed) => child.on("error", failed).on("close", ended));
    this.printed += output;
    this.#listen(phase);
    return { code, output: output.replaceAll("\r\n", "\n") };
  }

  /** Takes up what a process told the runner, and what the services were sent meanwhile. */
  #listen(phase) {
    const lines = (file) => readFileSync(file, "utf8").split(/\r?\n/).filter(Boolean);
    const pairs = (name) => Object.fromEntries(lines(join(this.root, name)).map((line) => line.split(/=(.*)/s).slice(0, 2)));
    this.added = { env: pairs("ENV"), path: lines(join(this.root, "PATH")) };
    Object.assign(this.#env, this.added.env);
    this.#state = pairs("STATE");
    this.#path = this.added.path.toReversed();
    const log = join(this.gh, "requests");
    const gh = existsSync(log) ? lines(log) : [];
    const { github, elsewhere } = this.services.asked;
    const api = [...github, ...elsewhere];
    this.requests[phase].push(...api.slice(this.#seen.github), ...gh.slice(this.#seen.gh));
    this.#seen = { github: api.length, gh: gh.length };
  }

  /** What the action added to the requests of a job whose own steps made `own` calls. */
  addedRequests(own) {
    const steps = [...this.requests.steps];
    for (let n = 0; n < own; n += 1) {
      const at = steps.indexOf(REQUESTED);
      if (at < 0) throw new Error(`the steps made ${own} requests, and gh was sent ${this.requests.steps}`);
      steps.splice(at, 1);
    }
    return { pre: this.requests.pre, main: this.requests.main, steps, post: this.requests.post };
  }

  /** The store's files under `records/`, by the name an archive of the store gives each. */
  kept() {
    if (!existsSync(join(this.store, "records"))) return {};
    const found = readdirSync(this.store, { recursive: true, withFileTypes: true }).filter((entry) => entry.isFile());
    const named = found.map((entry) => join(entry.parentPath, entry.name)).map((file) => [file.slice(this.store.length + 1).replaceAll("\\", "/"), readFileSync(file)]);
    return Object.fromEntries(named.filter(([name]) => name.startsWith("records/")));
  }

  records() {
    const text = Object.values(this.kept()).map(String).join("");
    return text.split("\n").filter(Boolean).map((line) => JSON.parse(line));
  }

  summary() {
    return readFileSync(join(this.root, "STEP_SUMMARY"), "utf8").replaceAll("\r\n", "\n");
  }

  /** `onevcs usage report` over the job's store, asked as a person would. */
  async report(window) {
    const { code, output } = await this.#run("checks", this.release.binary, ["usage", "report", "--window", window, "--by", "tool,caller"], {});
    if (code !== 0) throw new Error(output);
    return output;
  }

  async end() {
    await this.services.stop();
    // Windows deletes no file that takes no writing.
    for (const name of COMMAND_FILES) chmodSync(join(this.root, name), 0o666);
    rmSync(this.root, { recursive: true, force: true, maxRetries: 5 });
  }
}
