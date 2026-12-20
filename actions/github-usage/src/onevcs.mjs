// Installs the onevcs binary of this action's own release, and runs it. It comes from the npm
// registry, which answers without a GitHub API request.
import { execFileSync } from "node:child_process";
import { createHash } from "node:crypto";
import { readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { gunzipSync } from "node:zlib";

// How long a download or a command of onevcs's may take. No journey waits either out: it would
// hold the gate for the minute, and an expired wait throws where a refused download and a
// command that fails do, which the action's test drives.
const WAIT_MS = 60_000;

/** The release this action is part of: the runner unpacks the whole repository at its ref. */
export function version() {
  const manifest = readFileSync(new URL("../../../crates/onevcs/Cargo.toml", import.meta.url), "utf8");
  const found = /^\[package\]$[^]*?^version = "([^"]+)"$/m.exec(manifest);
  if (!found) throw new Error("crates/onevcs/Cargo.toml states no version");
  return found[1];
}

async function fetched(url) {
  const answer = await fetch(url, { signal: AbortSignal.timeout(WAIT_MS) });
  if (!answer.ok) throw new Error(`${url} answered ${answer.status}`);
  return answer;
}

/** The contents of `wanted` in an uncompressed tar archive. */
function entry(tar, wanted) {
  const text = (from, length) => tar.toString("latin1", from, from + length).split("\0")[0];
  for (let at = 0; at + 512 <= tar.length; ) {
    const digits = text(at + 124, 12).trim();
    const [begin, end] = [at + 512, at + 512 + Number.parseInt(digits, 8)];
    if (!/^[0-7]+$/.test(digits) || end > tar.length) break;
    if (text(at, 100) === wanted) return tar.subarray(begin, end);
    at = begin + Math.ceil((end - begin) / 512) * 512;
  }
  throw new Error(`the package holds no whole ${wanted}`);
}

/** Puts the binary into `directory` and answers its path. */
export async function install(directory) {
  // Where npm itself is told of a mirror.
  const registry = process.env.NPM_CONFIG_REGISTRY || process.env.npm_config_registry || "https://registry.npmjs.org/";
  const name = `onevcs-cli-${process.platform}-${process.arch}`;
  const at = new URL(`${name}/${version()}`, registry.replace(/\/*$/, "/"));
  const { dist } = await (await fetched(at)).json();
  if (typeof dist?.tarball !== "string" || typeof dist?.integrity !== "string")
    throw new Error(`${at} names no package to download`);
  const packed = Buffer.from(await (await fetched(dist.tarball)).arrayBuffer());
  const digest = `sha512-${createHash("sha512").update(packed).digest("base64")}`;
  if (!dist.integrity.split(/\s+/).includes(digest))
    throw new Error(`${dist.tarball} is not the package the registry published`);
  const program = process.platform === "win32" ? "onevcs.exe" : "onevcs";
  const path = join(directory, program);
  writeFileSync(path, entry(gunzipSync(packed), `package/bin/${program}`), { mode: 0o755 });
  return path;
}

/** Runs the onevcs at `path` and answers what it printed. */
export function run(path, args, env = process.env) {
  return execFileSync(path, args, { encoding: "utf8", env, stdio: ["ignore", "pipe", "pipe"], timeout: WAIT_MS });
}
