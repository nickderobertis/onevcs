// The job's own records, as far as naming its artifact needs them read.
import { readdirSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { gunzipSync } from "node:zlib";

/** Every file of `root`'s records, and the epoch seconds of the first and last call in them. */
export function recorded(root) {
  let entries;
  try {
    entries = readdirSync(join(root, "records"), { recursive: true, withFileTypes: true });
  } catch (error) {
    if (error.code === "ENOENT") return undefined;
    throw error;
  }
  const files = entries.filter((entry) => entry.isFile()).map((entry) => join(entry.parentPath, entry.name));
  if (files.length === 0) return undefined;
  let [first, last] = [Infinity, -Infinity];
  for (const file of files) {
    const kept = readFileSync(file);
    const lines = (file.endsWith(".gz") ? gunzipSync(kept) : kept).toString("utf8").split("\n");
    for (const line of lines) {
      const at = Math.floor(calledAt(line) / 1000);
      if (!Number.isFinite(at)) continue;
      first = Math.min(first, at);
      last = Math.max(last, at);
    }
  }
  if (last === -Infinity) throw new Error("no record in them says when its call was made");
  return { files, first, last };
}

/** A line no reader can take is kept in the artifact all the same, and dates nothing. */
function calledAt(line) {
  try {
    return Date.parse(JSON.parse(line).at);
  } catch {
    return Number.NaN;
  }
}
