// Report one registered budget's figure from the telemetry the workload kept; nothing is
// measured here. onebudgetspec judges the figure.
import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { report } from "@onebudgetspec/sdk";

// llmlint: ignore-block[boundary_inputs_validated] The workload writes this record and onebudgetspec owns the numeric result and threshold checks; a second validator here would be a second answer to either.
const median = (samples) => {
  const sorted = [...samples].sort((a, b) => a - b);
  const middle = sorted.length >> 1;
  return sorted.length % 2 ? sorted[middle] : (sorted[middle - 1] + sorted[middle]) / 2;
};
const seconds = (value) => `${value.toFixed(2)} s`;
const mb = (bytes) => bytes / 1e6;

const figures = {
  // Every process counts: the slowest single one of all seventy is the figure.
  "answer-seconds": ({ runs, full, github_ms, load1_before, load1_after }) => [
    Math.max(...Object.values(runs).flatMap((read) => read.seconds)),
    Object.entries(runs)
      .map(
        ([name, read]) =>
          `${name}: median ${seconds(median(read.seconds))}, slowest ${seconds(Math.max(...read.seconds))}, ` +
          `CPU ${seconds(median(read.cpu_seconds))}, ${mb(full[name].bytes).toFixed(1)} MB read, ` +
          `${full[name].opens} opens, ${full[name].proc_reads} reads under /proc, ` +
          `${full[name].git} git processes, ` +
          `${seconds((full[name].github_requests * github_ms) / 1000)} waiting on GitHub`,
      )
      .join("; ") + `; load1 ${load1_before} to ${load1_after}`,
  ],
  // Over the reads measured at both sizes.
  "read-growth": ({ small, full, stream_bytes }) => [
    Math.max(...Object.keys(small).map((name) => mb(full[name].bytes - small[name].bytes))),
    Object.keys(small)
      .map(
        (name) =>
          `${name}: ${mb(small[name].bytes).toFixed(1)} to ${mb(full[name].bytes).toFixed(1)} MB, ` +
          `${small[name].opens} to ${full[name].opens} opens`,
      )
      .join("; ") + `; streams ${mb(stream_bytes.small).toFixed(0)} to ${mb(stream_bytes.full).toFixed(0)} MB`,
  ],
};
// llmlint: ignore-end[boundary_inputs_validated]

const [name = "", record = ""] = process.argv.slice(2);
if (!Object.hasOwn(figures, name) || !record) {
  console.error(
    `history budget: ${JSON.stringify(name)} over ${JSON.stringify(record)} names no figure\n` +
      `next: pass one of ${Object.keys(figures).join(", ")} and the workload's record`,
  );
  process.exit(2);
}
try {
  const kept = JSON.parse(readFileSync(resolve(record), "utf8"));
  if (!report(...figures[name](kept))) throw new Error("ONEBUDGETSPEC_RESULT is missing");
} catch (error) {
  console.error(
    `history budget: ${error.message}\nnext: run 'just nx run onevcs-history-workload:budgets', which makes the telemetry and reads it`,
  );
  process.exitCode = 1;
}
