// Bundles the artifact client into dist/, which is committed because a runner runs an
// action from its checkout and installs nothing. `--check` refuses a dist/ that is not what
// the locked client bundles to.
import { readFileSync, writeFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { build } from "esbuild";

const given = process.argv.slice(2);
const isCheck = given[0] === "--check";
if (given.length > Number(isCheck)) {
  console.error(`build.mjs takes --check or nothing, not ${given.join(" ")}\nnext: run 'just usage-action-bundle'`);
  process.exit(2);
}

const at = (path) => fileURLToPath(new URL(path, import.meta.url));
const bundled = await build({
  absWorkingDir: at("."),
  entryPoints: ["src/artifact-client.mjs"],
  bundle: true,
  format: "cjs",
  outfile: "dist/artifact.cjs",
  platform: "node",
  target: "node24",
  write: false,
});
const [{ contents, path }] = bundled.outputFiles;
if (isCheck) {
  if (!readFileSync(path).equals(contents)) {
    console.error("actions/github-usage/dist/artifact.cjs is not the bundle of the locked client\nnext: run 'just usage-action-bundle' and commit it");
    process.exitCode = 1;
  }
} else writeFileSync(path, contents);
