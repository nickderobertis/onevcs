import test from "node:test";
import assert from "node:assert/strict";
import { execFileSync, spawnSync } from "node:child_process";
import { mkdtempSync, mkdirSync, readFileSync, writeFileSync, rmSync } from "node:fs";
import { dirname, resolve, join } from "node:path";
import YAML from "yaml";
import { NON_PR_EVENTS } from "../macos-policy.mjs";
import { expression, glob, interpolate } from "../workflow-graph.mjs";
const root = resolve(".");
export const protectedNames = [
    "cross (macos-latest)",
    "cross (windows-latest)",
    "deny",
    "gate",
    "install (macos-latest)",
    "install (ubuntu-latest)",
    "install (windows-latest)",
    "llmlint",
    "msrv",
    "pr-title",
    "visual-docs / report (x86_64, shots/current, shots/verify, Visual docs)",
];
// Every changelog the classifier exempts, each given a history of its own below.
const { changelogs } = JSON.parse(
    readFileSync(join(root, ".github/release-only-paths.json"), "utf8"),
);
export function history() {
    const scratch =
        process.env.ONEPIPELINE_NODE_SCRATCH_DIR ||
        resolve(".github/.telemetry");
    mkdirSync(scratch, { recursive: true });
    const dir = mkdtempSync(join(scratch, "macos-history-"));
    const git = (...args) =>
        execFileSync("git", args, { cwd: dir, encoding: "utf8" }).trim();
    git("init", "-q");
    git("config", "user.email", "test@example.invalid");
    git("config", "user.name", "Policy test");
    mkdirSync(join(dir, "crates/onevcs"), { recursive: true });
    for (const path of changelogs) {
        mkdirSync(dirname(join(dir, path)), { recursive: true });
        writeFileSync(join(dir, path), "# Changes\n");
    }
    const manifest =
        '[package]\nname = "onevcs"\nversion = "0.1.0"\n[dependencies]\nserde = "1"\n';
    writeFileSync(join(dir, "crates/onevcs/Cargo.toml"), manifest);
    const lock =
        'version = 4\n[[package]]\nname = "onevcs"\nversion = "0.1.0"\n[[package]]\nname = "onevcs"\nversion = "1.0.0"\nsource = "registry+https://github.com/rust-lang/crates.io-index"\nchecksum = "registry-checksum"\n';
    writeFileSync(join(dir, "Cargo.lock"), lock);
    writeFileSync(join(dir, "source.rs"), "fn main() {}\n");
    git("add", ".");
    git("commit", "-qm", "base");
    const base = git("rev-parse", "HEAD");
    const refs = {};
    for (const kind of ["source", "version", "dependency", ...changelogs, "registry-dependency"]) {
        git("checkout", "-q", "--detach", base);
        writeFileSync(
            join(dir, "crates/onevcs/Cargo.toml"),
            kind === "version"
                ? manifest.replace("0.1.0", "0.2.0")
                : kind === "dependency"
                  ? manifest.replace('serde = "1"', 'serde = "2"')
                  : manifest,
        );
        if (kind === "registry-dependency")
            writeFileSync(
                join(dir, "Cargo.lock"),
                lock.replace('version = "1.0.0"', 'version = "2.0.0"'),
            );
        if (kind === "source")
            writeFileSync(
                join(dir, "source.rs"),
                'fn main() { println!("change"); }\n',
            );
        if (changelogs.includes(kind))
            writeFileSync(
                join(dir, kind),
                "# Changes\n\n## 0.2.0\n- Updated release notes.\n",
            );
        git("add", ".");
        git("commit", "-qm", kind);
        refs[kind] = git("rev-parse", "HEAD");
    }
    const classify = (
        kind,
        {
            fork = false,
            branch = "release-plz-2026",
            author = "nickderobertis",
            title = "chore: release",
            malformed = false,
            malformedData = false,
            head = refs[kind],
            eventName = "pull_request",
        } = {},
    ) => {
        const event = {
            repository: { full_name: "nickderobertis/onevcs" },
            pull_request: {
                title,
                user: { login: author },
                head: {
                    ref: branch,
                    repo: {
                        full_name: fork
                            ? "someone/fork"
                            : "nickderobertis/onevcs",
                    },
                },
            },
        };
        if (malformedData) {
            event.repository.full_name = 1;
            event.pull_request.head.repo.full_name = 1;
            event.pull_request.head.ref = ["release-plz-forged"];
        }
        const path = join(dir, "event.json");
        writeFileSync(path, malformed ? "{" : JSON.stringify(event));
        return JSON.parse(
            execFileSync(
                "node",
                [
                    join(root, ".github/macos-policy.mjs"),
                    "classify",
                    "--event",
                    path,
                    "--base",
                    base,
                    "--head",
                    head,
                ],
                {
                    cwd: dir,
                    encoding: "utf8",
                    env: { ...process.env, GITHUB_EVENT_NAME: eventName },
                },
            ),
        );
    };
    return {
        dir,
        base,
        refs,
        classify,
        cleanup: () => rmSync(dir, { recursive: true, force: true }),
    };
}
test("real git semantic classifier admits only same-repo release versions", () => {
    const h = history();
    try {
        assert.equal(h.classify("version").isReleaseOnly, true);
        assert.ok(changelogs.includes("crates/onevcs-usage-report/CHANGELOG.md"));
        for (const changelog of changelogs) {
            const answer = h.classify(changelog);
            assert.equal(answer.isReleaseOnly, true, changelog);
            assert.equal(answer.macosRequired, false, changelog);
            for (const options of [{ fork: true }, { branch: "feature" }])
                assert.equal(
                    h.classify(changelog, options).macosRequired,
                    true,
                    changelog,
                );
        }
        assert.equal(
            h.classify("version", { malformedData: true }).macosRequired,
            true,
        );
        assert.equal(
            h.classify("version", { author: "github-actions[bot]" })
                .isReleaseOnly,
            true,
        );
        for (const options of [
            { branch: "feature", author: "github-actions[bot]" },
            { branch: "feature", title: "chore: release" },
            { fork: true },
            { malformed: true },
            { head: "missing" },
        ])
            assert.equal(h.classify("version", options).macosRequired, true);
        for (const kind of ["source", "dependency", "registry-dependency"])
            assert.equal(h.classify(kind).macosRequired, true);
        assert.equal(
            h.classify("source", { eventName: "push", malformed: true })
                .macosRequired,
            false,
        );
        // Every known non-PR automatic event stays Mac-free, whatever the diff,
        // branch or ownership; an event nobody decided about fails closed.
        for (const eventName of NON_PR_EVENTS)
            for (const kind of ["source", "version", "dependency"])
                for (const fork of [false, true]) {
                    const answer = h.classify(kind, {
                        eventName,
                        fork,
                        branch: "release-plz-2026",
                    });
                    assert.equal(answer.macosRequired, false, eventName);
                    assert.equal(answer.isReleaseOnly, false, eventName);
                    assert.match(answer.reason, new RegExp(eventName));
                }
        for (const eventName of ["merge_group", "pull_request_target"]) {
            const answer = h.classify("version", {
                eventName,
                branch: "release-plz-2026",
            });
            assert.equal(answer.macosRequired, true, eventName);
            assert.equal(answer.isReleaseOnly, false, eventName);
            assert.match(answer.reason, new RegExp(`unrecognised event "${eventName}"`));
        }
    } finally {
        h.cleanup();
    }
});
test("carriers drive production command over GitHub success/failure/cancel/skip/missing outcomes", () => {
    for (const lane of ["cross", "install"]) {
        const invoke = (needs) =>
            spawnSync(
                "node",
                [".github/required-result.mjs", lane, JSON.stringify(needs)],
                { encoding: "utf8" },
            );
        const needs = {
            changes: {
                result: "success",
                outputs: { rust: "true", macos_required: "true" },
            },
            "macos-pr": { result: "success" },
            gate: { result: "success" },
        };
        assert.equal(invoke(needs).status, 0);
        for (const result of ["failure", "cancelled", "skipped", undefined]) {
            assert.notEqual(
                invoke({ ...needs, "macos-pr": { result } }).status,
                0,
            );
            assert.notEqual(
                invoke({ ...needs, changes: { ...needs.changes, result } })
                    .status,
                0,
            );
            assert.notEqual(invoke({ ...needs, gate: { result } }).status, 0);
        }
        const omitted = {
            ...needs,
            changes: {
                result: "success",
                outputs: { rust: "true", macos_required: "false" },
            },
            "macos-pr": { result: "skipped" },
        };
        const result = invoke(omitted);
        assert.equal(result.status, 0);
        assert.match(result.stdout, /omitted/);
        assert.doesNotMatch(result.stdout, /passed/);
        assert.match(result.stdout, /Mac classifier authorizes omission/);
        const pathOmitted = invoke({
            ...omitted,
            changes: {
                result: "success",
                outputs: { rust: "false", macos_required: "true" },
            },
        });
        assert.equal(pathOmitted.status, 0);
        assert.match(pathOmitted.stdout, /Rust path filter reports unaffected/);
        assert.doesNotMatch(pathOmitted.stdout, /passed/);
        for (const malformed of [
            null,
            [],
            {},
            { changes: { result: "success" } },
        ])
            assert.notEqual(invoke(malformed).status, 0);
        assert.notEqual(
            invoke({ ...omitted, "macos-pr": { result: "failure" } }).status,
            0,
        );
    }
});

const PER_CHANGE = ["ci.yml:gate", "ci.yml:sweep", "release.yml:test"];
const RELEASE_ONLY = ["ci.yml:sweep"];
// Every budgets file here: the Nx target and recipe that measure it, the report they
// save and the jobs that upload it, or `unmeasured` with why this CI does not run it.
const BUDGET_FILES = {
    ".github/budgets.yaml": {
        budgets: ["onevcs-macos-jobs-per-run", "onevcs-macos-runs-per-change"],
        target: "github-workflows:budgets",
        recipe: "_github-workflows-budgets",
        report: "budget-reports/github-workflows.json",
        jobs: PER_CHANGE,
    },
    "budgets.yaml": {
        budgets: [
            "recoverable-git-executions-cold",
            "recoverable-git-executions-warm",
            "recoverable-git-executions-cold-10x",
            "recoverable-git-executions-warm-10x",
            "recoverable-host-git-executions-warm",
            "recoverable-journey-time",
            "recoverable-decision-latency-labelled-warm",
            "recoverable-decision-latency-labelled-warm-10x",
            "recoverable-host-decision-latency-warm",
            "recoverable-decision-latency-labelled-cold",
        ],
        target: "onevcs:budgets",
        recipe: "budgets",
        report: "budget-reports/onevcs.json",
        jobs: PER_CHANGE,
    },
    "crates/onevcs/budgets.yaml": {
        budgets: [
            "public-boundary-check-latency",
            "public-boundary-sanitize-latency",
            "draft-early-lift-added-host-requests",
            "retire-hour-host-requests",
            "recovery-cache-size",
            "session-close-backlog-time",
            "export-wall-time",
            "export-source-lfs-download",
            "check-watch-hour-host-requests",
            "boundary-question-github-requests",
        ],
        target: "onevcs:budgets",
        recipe: "budgets",
        report: "budget-reports/onevcs.json",
        jobs: PER_CHANGE,
    },
    "crates/onevcs/tests/usage-workload/budgets.yaml": {
        budgets: [
            "usage-pass-through-overhead",
            "usage-report-ci-fetch-requests",
            "usage-report-exhausted-hour-latency",
            "usage-local-store-size",
        ],
        target: "onevcs-usage-workload:budgets",
        recipe: "_usage-workload-budgets",
        report: "budget-reports/usage-workload.json",
        jobs: PER_CHANGE,
    },
    "crates/onevcs/tests/history-workload/budgets.yaml": {
        budgets: [
            "onevcs-history-answer-seconds",
            "onevcs-unrelated-history-read-growth",
        ],
        target: "onevcs-history-workload:budgets",
        recipe: "_history-workload-budgets",
        report: "budget-reports/history-workload.json",
        jobs: PER_CHANGE,
    },
    "actions/github-usage/budgets.yaml": {
        budgets: ["usage-action-added-requests"],
        target: "onevcs-usage-action:budgets",
        recipe: "_usage-action-budgets",
        report: "budget-reports/usage-action.json",
        jobs: PER_CHANGE,
    },
    "crates/onevcs/tests/pool-workload/budgets.yaml": {
        budgets: ["pool-maintain-overhead-seconds"],
        target: "onevcs-pool-workload:workload",
        recipe: "_pool-workload",
        report: "budget-reports/pool-workload.json",
        jobs: RELEASE_ONLY,
    },
    "pool-maintenance/budgets.yaml": {
        budgets: ["onevcs-pool-maintenance-seconds"],
        target: "pool-maintenance:budgets-host",
        recipe: "_pool-maintenance-budgets",
        report: "budget-reports/pool-maintenance.json",
        jobs: RELEASE_ONLY,
    },
};

// The tracked files the list is compared with, as text a planted case can edit.
function budgetSources() {
    const paths = execFileSync("git", ["ls-files", "-z"], { encoding: "utf8" })
        .split("\0")
        .filter((path) =>
            /(^|\/)(budgets\.yaml|project\.json)$|^justfile$|^nx\.json$|^\.github\/workflows\/[^/]+\.ya?ml$/.test(
                path,
            ),
        );
    return Object.fromEntries(
        paths.map((path) => [
            path,
            readFileSync(join(root, path), "utf8").replace(/\r\n/g, "\n"),
        ]),
    );
}
const matching = (sources, pattern) =>
    Object.entries(sources).filter(([path]) => pattern.test(path));
const commentedJson = (text) => JSON.parse(text.replace(/^\s*\/\/.*$/gm, ""));

function recipesOf(justfile) {
    const recipes = {};
    let current;
    for (const line of justfile.split("\n")) {
        const header = line.match(/^([\w-]+)((?:\s[^:]*)?):(?!=)(.*)$/);
        if (header) {
            current = header[1];
            recipes[current] = { needs: header[3].match(/[\w-]+/g) || [], body: "" };
        } else if (/^\s/.test(line) && current) recipes[current].body += line + "\n";
        else if (line) current = undefined;
    }
    return recipes;
}
const CHECKER = /onebudgetspec" check /;

// Every budgets check a shell text ends up running, by recipe name: through the recipes
// it calls, the Nx targets those ask for, and the targets those depend on.
function measuredBy(text, { recipes, targets, defaults }) {
    const found = new Set();
    const seen = new Set();
    const once = (key, visit) => seen.has(key) || (seen.add(key), visit());
    const target = (project, name) => {
        const spec = targets[project]?.[name];
        if (!spec) return;
        once(`${project}:${name}`, () => {
            shell(spec.command || "");
            for (const need of spec.dependsOn ?? defaults[name]?.dependsOn ?? []) {
                const wanted = typeof need === "string" ? { target: need } : need;
                const owners = wanted.target.startsWith("^")
                    ? Object.keys(targets)
                    : [wanted.projects ?? project].flat();
                for (const owner of owners) target(owner, wanted.target.replace("^", ""));
            }
        });
    };
    const recipe = (name, args) =>
        once(`just ${name} ${args}`, () => {
            const { needs, body } = recipes[name];
            for (const need of needs) if (recipes[need]) recipe(need, "");
            if (CHECKER.test(body)) found.add(name);
            shell(body.replace(/\{\{\s*args\s*\}\}/gi, args));
        });
    const shell = (script) => {
        for (const [, name, args] of script.matchAll(/\bjust\s+([\w-]+)([^\n&|;]*)/g))
            if (recipes[name]) recipe(name, args.trim());
        for (const [, names] of script.matchAll(/\s-t\s+([\w,-]+)/g))
            for (const name of names.split(","))
                for (const project of Object.keys(targets)) target(project, name);
        for (const [, project, name] of script.matchAll(/\brun\s+([\w-]+):([\w-]+)/g))
            target(project, name);
    };
    shell(text);
    return found;
}

// Whether a step still runs after an earlier one ended this way.
const runsAfter = (step, result) =>
    Boolean(expression(step.if ?? "success()", { needs: { earlier: { result } } }));

function budgetWiringProblems(sources, list = BUDGET_FILES) {
    const problems = [];
    const expect = (held, problem) => held || problems.push(problem);
    const recipes = recipesOf(sources.justfile);
    const targets = Object.fromEntries(
        matching(sources, /(^|\/)project\.json$/)
            .map(([, text]) => commentedJson(text))
            .map((project) => [project.name, project.targets || {}]),
    );
    const graph = {
        recipes,
        targets,
        defaults: commentedJson(sources["nx.json"]).targetDefaults,
    };
    const jobs = Object.fromEntries(
        matching(sources, /^\.github\/workflows\//).flatMap(([path, text]) =>
            Object.entries(YAML.parse(text).jobs).map(([id, job]) => [
                `${path.split("/").at(-1)}:${id}`,
                job,
            ]),
        ),
    );
    const measuring = Object.fromEntries(
        Object.entries(jobs).map(([id, job]) => [
            id,
            (job.steps || []).map((step) => measuredBy(step.run || "", graph)),
        ]),
    );

    const files = matching(sources, /(^|\/)budgets\.yaml$/);
    for (const path of Object.keys(list))
        expect(path in sources, `${path} is listed and does not exist`);
    for (const [path, text] of files) {
        const entry = list[path];
        if (!entry) {
            problems.push(`${path} is missing from the list`);
            continue;
        }
        const budgets = YAML.parse(text).budgets;
        const ids = budgets.map((budget) => budget.id);
        for (const id of ids)
            expect(entry.budgets.includes(id), `${path}: ${id} is missing from the list`);
        for (const id of entry.budgets)
            expect(ids.includes(id), `${path}: ${id} is listed and does not exist`);
        if (entry.unmeasured) continue;

        const command = (recipes[entry.recipe]?.body || "")
            .split("\n")
            .find((line) => CHECKER.test(line) && line.split(/\s+/).includes(path));
        expect(command, `${entry.recipe} does not check ${path}`);
        expect(
            command?.match(/--save-results\s+(\S+)/)?.[1] === entry.report,
            `${entry.recipe} does not save ${entry.report}`,
        );
        const label = command?.match(/--label\s+(\S+)/)?.[1];
        for (const budget of budgets)
            expect(
                !label || budget.labels?.includes(label),
                `${path}: ${entry.recipe} leaves out ${budget.id}, which has no label ${label}`,
            );

        const [project, name] = entry.target.split(":");
        const target = targets[project]?.[name];
        expect(
            target?.command === `just ${entry.recipe}`,
            `${entry.target} does not run ${entry.recipe}`,
        );
        // Asked of an uncached target too, so that caching it later loses no report.
        expect(
            target?.outputs?.includes(`{workspaceRoot}/${entry.report}`),
            `${entry.target} does not name ${entry.report} in its outputs`,
        );
        const running = Object.keys(jobs).filter((id) =>
            measuring[id].some((found) => found.has(entry.recipe)),
        );
        for (const id of running)
            expect(entry.jobs.includes(id), `${path}: ${id} measures it and is not listed`);
        for (const id of entry.jobs)
            expect(running.includes(id), `${path}: ${id} is listed and does not measure it`);
    }

    const listed = Object.values(list).filter((entry) => !entry.unmeasured);
    for (const [name, { body }] of Object.entries(recipes))
        expect(
            !CHECKER.test(body) || listed.some((entry) => entry.recipe === name),
            `${name} checks budgets and is missing from the list`,
        );
    for (const id of new Set(listed.flatMap((entry) => entry.jobs))) {
        const artifact = `budget-check-results-${id.split(":")[1]}`;
        const steps = jobs[id]?.steps || [];
        const upload = steps.findIndex(
            (step) =>
                step.uses?.startsWith("actions/upload-artifact@") &&
                step.with?.name === artifact,
        );
        if (upload < 0) {
            problems.push(`${id} uploads no ${artifact}`);
            continue;
        }
        for (const entry of listed.filter((one) => one.jobs.includes(id)))
            expect(
                entry.report.startsWith(steps[upload].with.path),
                `${id} does not upload ${entry.report}`,
            );
        expect(
            upload > measuring[id].findLastIndex((found) => found.size),
            `${id} uploads ${artifact} before it has measured`,
        );
        for (const result of ["success", "failure"])
            expect(
                runsAfter(steps[upload], result),
                `${id} skips its upload of ${artifact} after a ${result}`,
            );
    }
    return problems;
}

test("every budget here is saved by its check and uploaded by the jobs that run it", () => {
    const sources = budgetSources();
    assert.deepEqual(budgetWiringProblems(sources), []);

    const planted = (path, from, to, expected) => {
        const text = sources[path] ?? "";
        const edited = text.replace(from, to);
        assert.notEqual(edited, text, `the case for ${expected} changed nothing`);
        const problems = budgetWiringProblems({ ...sources, [path]: edited });
        assert.ok(
            problems.some((problem) => expected.test(problem)),
            `${expected} is not among ${JSON.stringify(problems)}`,
        );
    };
    const extra = "budgets:\n  - id: planted-budget\n";
    planted("crates/new/budgets.yaml", "", extra, /crates\/new\/budgets\.yaml is missing/);
    planted("budgets.yaml", /budgets:\n/, extra, /planted-budget is missing/);
    planted(
        "pool-maintenance/budgets.yaml",
        /budgets:\n/,
        extra,
        /leaves out planted-budget/,
    );
    for (const { recipe, report } of Object.values(BUDGET_FILES))
        planted(
            "justfile",
            ` --save-results ${report}`,
            "",
            new RegExp(`^${recipe} does not save`),
        );
    planted(
        "justfile",
        /^pool-maintenance:/m,
        '_planted:\n    @"x/onebudgetspec" check other.yaml\n\npool-maintenance:',
        /^_planted checks budgets/,
    );
    const project = commentedJson(sources["crates/onevcs/project.json"]);
    project.targets.budgets.cache = true;
    delete project.targets.budgets.outputs;
    planted(
        "crates/onevcs/project.json",
        /[^]*/,
        () => JSON.stringify(project),
        /^onevcs:budgets does not name budget-reports\/onevcs\.json in its outputs/,
    );
    for (const id of PER_CHANGE) {
        const [file, job] = id.split(":");
        const path = `.github/workflows/${file}`;
        const step = (edit) => () => {
            const workflow = YAML.parse(sources[path]);
            const { steps } = workflow.jobs[job];
            edit(
                steps,
                steps.findIndex((one) => one.with?.name?.startsWith("budget-check-results-")),
            );
            return YAML.stringify(workflow);
        };
        planted(
            path,
            /[^]*/,
            step((steps, at) => steps.splice(at, 1)),
            new RegExp(`^${id} uploads no`),
        );
        planted(
            path,
            /[^]*/,
            step((steps, at) => delete steps[at].if),
            new RegExp(`^${id} skips its upload .* after a failure`),
        );
    }
    planted(
        ".github/workflows/ci.yml",
        "run: just msrv",
        "run: just check",
        /ci\.yml:msrv measures it and is not listed/,
    );
});

test("budget-results collects each pull request after its measuring jobs, and each push to main alone", () => {
    const read = (file) =>
        YAML.parse(readFileSync(join(root, ".github/workflows", file), "utf8"));
    const ci = read("ci.yml");
    const push = read("budget-results.yml");
    const collected = ci.jobs["budget-results"];
    const alone = push.jobs["budget-results"];

    // release.yml's upload belongs to a run of its own, which no pull request collects.
    const measuring = PER_CHANGE.filter((id) => id.startsWith("ci.yml:")).map(
        (id) => id.split(":")[1],
    );
    assert.deepEqual(collected.needs, measuring);
    assert.ok("pull_request" in ci.on && !ci.on.pull_request);
    const scheduled = (event_name, result) =>
        expression(collected.if, {
            github: { event_name },
            needs: Object.fromEntries(measuring.map((id) => [id, { result }])),
        });
    for (const result of ["success", "failure", "cancelled", "skipped"]) {
        assert.equal(scheduled("pull_request", result), true, result);
        assert.equal(scheduled("push", result), false, result);
    }

    assert.deepEqual(push.on, { push: { branches: ["main"] } });
    assert.deepEqual(Object.keys(push.jobs), ["budget-results"]);
    assert.equal(alone.if, undefined);
    const groups = (sha) =>
        [push, alone].map(({ concurrency }) => {
            assert.equal(concurrency["cancel-in-progress"], false);
            return concurrency.group.replace(/\$\{\{.*?\}\}/g, (part) =>
                interpolate(part, { github: { sha, ref: "refs/heads/main" } }),
            );
        });
    const [first, second] = [groups("a".repeat(40)), groups("b".repeat(40))];
    assert.equal(new Set([...first, ...second]).size, 4, `${first} ${second}`);

    // Only a pull request has the standing comment to write; a push looks its change up.
    for (const [job, pullRequests] of [
        [collected, "write"],
        [alone, "read"],
    ]) {
        assert.deepEqual(job.permissions, {
            contents: "read",
            actions: "read",
            "pull-requests": pullRequests,
        });
        const [checkout, action, ...rest] = job.steps;
        assert.deepEqual(rest, []);
        assert.equal(checkout.with["fetch-depth"], 0);
        assert.equal(action.uses, "nickderobertis/onebudgetspec-github-action@v1");
        assert.equal(action.with["collect-only"], true);
        for (const id of measuring)
            assert.ok(
                glob(action.with["saved-results-artifacts"], `budget-check-results-${id}`),
                id,
            );
    }

    assert.ok(!protectedNames.includes(collected.name ?? "budget-results"));
    for (const [id, job] of Object.entries(ci.jobs))
        assert.ok(![job.needs].flat().includes("budget-results"), `${id} waits for it`);
});
