// Where the action keeps things in the runner's temporary directory, which lasts one job.
import { join } from "node:path";
import { variable } from "./runner.mjs";

export const store = () => join(variable("RUNNER_TEMP"), "github-usage");
export const tools = () => join(variable("RUNNER_TEMP"), "github-usage-tools");
