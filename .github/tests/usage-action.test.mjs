// Which workflow jobs carry the github-usage action: those handed one of the account's
// personal tokens that spend it through gh, onevcs or onetaskgraph, and no other.
import test from "node:test";
import assert from "node:assert/strict";
import { workflows } from "../workflow-graph.mjs";

const ACTION = /^nickderobertis\/onevcs\/actions\/github-usage@.+$/;
// No GitHub credential: what each is instead.
const NOT_PERSONAL_TOKENS = {
    CARGO_REGISTRY_TOKEN: "crates.io's",
    CLAUDE_CODE_OAUTH_TOKEN: "the model provider's",
    NPM_TOKEN: "npm's",
    ONEVCS_SMOKE_REPO: "a repository's name",
    OPENAI_API_KEY: "the model provider's",
    PYPI_TOKEN: "PyPI's",
};
// The jobs handed a personal token that call GitHub through none of the three, whose action
// would record nothing: the GitHub caller each runs instead.
const WITHOUT_A_RECORDED_CALL = {
    "release-plz.yml:guard":
        "makes no GitHub request: it only tests whether the secret is set",
};

const strings = (value) =>
    typeof value === "string"
        ? [value]
        : Object.values(value ?? {}).flatMap(strings);

/** The personal tokens `value` hands on, `*` where it hands on every secret there is. */
function personalTokens(value) {
    const found = strings(value)
        .flatMap((text) => text.match(/\$\{\{[^]*?\}\}/g) ?? [])
        .flatMap((text) => [
            ...text.matchAll(
                /\bsecrets\b(?:\s*\.\s*([\w-]+)|\s*\[\s*'([^']+)'\s*\])?/gi,
            ),
        ])
        .map(([, dotted, quoted]) => (dotted ?? quoted ?? "*").toUpperCase());
    return [...new Set(found)].filter(
        (name) => name !== "GITHUB_TOKEN" && !Object.hasOwn(NOT_PERSONAL_TOKENS, name),
    );
}

/** Every way `sources` places the action wrongly, each naming its job. */
function misplaced(sources) {
    const problems = [];
    const unmet = new Set(Object.keys(WITHOUT_A_RECORDED_CALL));
    for (const [file, { jobs, ...shared }] of Object.entries(sources))
        for (const [id, job] of Object.entries(jobs)) {
            const name = `${file}:${id}`;
            const tokens = personalTokens([shared, job]);
            if (job.secrets === "inherit") tokens.push("*");
            const uses = (job.steps ?? []).map((step) => step.uses ?? "");
            const runs = uses.some((used) => used.includes("actions/github-usage"));
            if (!tokens.length) {
                if (runs) problems.push(`${name} runs the action and is handed no personal token`);
                continue;
            }
            if (unmet.delete(name)) {
                if (runs) problems.push(`${name} runs the action and is listed as having nothing to record`);
            } else if (!ACTION.test(uses[0] ?? ""))
                problems.push(`${name} is handed ${tokens} and its first step is not the action`);
        }
    for (const name of unmet)
        problems.push(`${name} is listed and is no job handed a personal token`);
    return problems;
}

test("each job that spends a personal token through a recorded caller runs the action first, and no other job runs it", () => {
    assert.deepEqual(misplaced(workflows()), []);
});

const checkout = { uses: "actions/checkout@v4" };
const action = { uses: "nickderobertis/onevcs/actions/github-usage@main" };
const token = "${{ secrets.RELEASE_PLZ_TOKEN }}";
for (const [name, edit, problem] of [
    [
        "an added job handing a personal token to a step",
        (s) => (s["ci.yml"].jobs.added = { steps: [checkout, { run: "gh pr list", env: { GH_TOKEN: token } }] }),
        "ci.yml:added is handed RELEASE_PLZ_TOKEN and its first step is not the action",
    ],
    [
        "an added job of a workflow handing one to all its jobs",
        (s) => (s["added.yml"] = { env: { GH_TOKEN: "${{ secrets['OTHER_PAT'] }}" }, jobs: { added: { steps: [checkout] } } }),
        "added.yml:added is handed OTHER_PAT and its first step is not the action",
    ],
    [
        "an added call of a reusable workflow that inherits every secret",
        (s) => (s["ci.yml"].jobs.added = { uses: "./.github/workflows/called.yml", secrets: "inherit" }),
        "ci.yml:added is handed * and its first step is not the action",
    ],
    [
        "the action moved after another step",
        (s) => s["smoke.yml"].jobs.smoke.steps.unshift(checkout),
        "smoke.yml:smoke is handed RELEASE_PLZ_TOKEN and its first step is not the action",
    ],
    [
        "the action named by a local path, for which GitHub runs no pre",
        (s) => (s["smoke.yml"].jobs.smoke.steps[0] = { uses: "./actions/github-usage" }),
        "smoke.yml:smoke is handed RELEASE_PLZ_TOKEN and its first step is not the action",
    ],
    [
        "the action on a job handed no personal token",
        (s) => s["ci.yml"].jobs.gate.steps.unshift(action),
        "ci.yml:gate runs the action and is handed no personal token",
    ],
    [
        "the action on a listed job",
        (s) => s["release-plz.yml"].jobs.guard.steps.unshift(action),
        "release-plz.yml:guard runs the action and is listed as having nothing to record",
    ],
    [
        "a listed job that is gone",
        (s) => delete s["release-plz.yml"].jobs.guard,
        "release-plz.yml:guard is listed and is no job handed a personal token",
    ],
    [
        "a listed job that is handed the token no longer",
        (s) => delete s["release-plz.yml"].jobs.guard.steps[0].env,
        "release-plz.yml:guard is listed and is no job handed a personal token",
    ],
])
    test(`${name} is refused, naming the job`, () => {
        const sources = structuredClone(workflows());
        edit(sources);
        assert.deepEqual(misplaced(sources), [problem]);
    });
