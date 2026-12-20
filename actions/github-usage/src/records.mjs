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
      const called = calledAt(line);
      if (called === undefined) continue;
      const at = Math.floor(called / 1000);
      first = Math.min(first, at);
      last = Math.max(last, at);
    }
  }
  if (last === -Infinity) throw new Error("no record in them says when its call was made");
  return { files, first, last };
}

/**
 * When the call of the record in `line` was made, in epoch milliseconds. A line whose `at` is
 * not the record's own form, RFC 3339 in UTC to the millisecond, is kept in the artifact all
 * the same, and dates nothing.
 */
function calledAt(line) {
  try {
    const { at } = JSON.parse(line);
    const called = new Date(at);
    return called.toISOString() === at ? called.getTime() : undefined;
  } catch {
    return undefined;
  }
}
