// Has every later step of the job record the GitHub requests it makes.
import { execFileSync } from "node:child_process";
import { mkdirSync } from "node:fs";
import { join } from "node:path";
import { instance } from "./instance.mjs";
import { store, tools } from "./layout.mjs";
import { install } from "./onevcs.mjs";
import { attempt, enter, tell } from "./runner.mjs";

await enter(async () => {
  await attempt("keep when the job began", () => tell("GITHUB_STATE", `from=${Math.floor(Date.now() / 1000)}`));
  // First, and whatever becomes of the install: onevcs and onetaskgraph record for themselves.
  await attempt("name the job's store", () => tell("GITHUB_ENV", `ONEVCS_USAGE_DIR=${store()}`));
  await attempt("tell which instance of the job this is", () =>
    tell("GITHUB_ENV", `ONEVCS_USAGE_CI_INSTANCE=${instance(process.env)}`),
  );

  const directory = await attempt("make the install's directory", () => {
    mkdirSync(tools(), { recursive: true });
    return tools();
  });
  if (!directory) return;
  const onevcs = await attempt("download onevcs-cli", () => install(directory));
  if (!onevcs) return;
  await attempt("keep where onevcs is", () => tell("GITHUB_STATE", `onevcs=${onevcs}`));
  await attempt("install the gh shim", () => {
    const shim = join(directory, "shim");
    execFileSync(onevcs, ["usage", "shim", "install", "--dir", shim], { stdio: "pipe", timeout: 60_000 });
    tell("GITHUB_PATH", shim);
  });
});
