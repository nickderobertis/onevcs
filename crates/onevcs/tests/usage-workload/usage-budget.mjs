// Report one registered budget's figure from the telemetry the journeys kept; nothing is
// measured here. onebudgetspec judges the figure.
import { readFileSync } from "node:fs";
import { report } from "@onebudgetspec/sdk";

// llmlint: ignore-block[boundary_inputs_validated] The journeys write these records and onebudgetspec owns the numeric result and threshold checks; the budgets' task forbids a second validator here.
const kept = (name) =>
  JSON.parse(readFileSync(new URL(`../../../../target/budget-records/${name}.json`, import.meta.url), "utf8"));
const at = (samples, share) => {
  const sorted = [...samples].sort((a, b) => a - b);
  const rank = (sorted.length - 1) * share;
  const below = Math.floor(rank);
  const above = Math.min(below + 1, sorted.length - 1);
  return sorted[below] + (sorted[above] - sorted[below]) * (rank - below);
};
const mb = (bytes) => `${(bytes / 1e6).toFixed(2)} MB`;
const ms = (value) => `${value.toFixed(2)} ms`;

const figures = {
  "pass-through-overhead": () => {
    const run = kept("usage-workload");
    // Each way of making the call less the one before it, sample by sample: they ran in turn.
    const beyond = (way, before) => run[way].map((taken, call) => taken - run[before][call]);
    const added = beyond("recorded_ms", "direct_ms");
    return [
      at(added, 0.5),
      `p95 ${ms(at(added, 0.95))}; process start ${ms(at(beyond("unrecorded_ms", "direct_ms"), 0.5))}, ` +
        `debug-line parsing ${ms(at(beyond("parsed_ms", "unrecorded_ms"), 0.5))}, ` +
        `record append ${ms(at(beyond("recorded_ms", "parsed_ms"), 0.5))}; ` +
        `one record ${run.record_bytes} bytes; ${added.length} calls over ${run.records_before} records; ` +
        `the call itself ${ms(at(run.direct_ms, 0.5))}; load1 ${run.load1_before} to ${run.load1_after}`,
    ];
  },
  "ci-fetch-requests": () => {
    const { asks } = kept("usage-ci-fetch");
    const sent = (ask) => ask.artifact_lists + ask.artifact_downloads + ask.account_lookups;
    const spelled = asks.map(
      (ask, index) =>
        `ask ${index + 1}: ${ask.artifact_lists} artifact lists, ${ask.artifact_downloads} artifact downloads, ` +
        `${ask.account_lookups} account lookups`,
    );
    return [asks.reduce((total, ask) => total + sent(ask), 0), spelled.join("; ")];
  },
  "report-exhausted-hour": () => {
    const { store } = kept("usage-workload");
    return [
      store.report_ms / 1000,
      `process start ${ms(store.start_ms)}, read ${ms(store.read_ms - store.start_ms)}, ` +
        `aggregate ${ms(store.answered_ms - store.read_ms)}, each by reports of the same window that stop there; ` +
        `${store.records_read} records read of the window and the hours either side, ` +
        `the rest of the time finding it; load1 ${store.load1_before} to ${store.load1_after}`,
    ];
  },
  "local-store-size": () => {
    const { store } = kept("usage-workload");
    const each = (bytes) => `${(bytes / store.records).toFixed(1)} bytes a record and ${mb(bytes)} a day`;
    const { plain_bytes: plain, compressed_bytes: compressed } = store;
    return [
      (plain * 2 + compressed * 28) / 1e6,
      `plain ${each(plain)}, compressed ${each(compressed)}; ` +
        `${store.records} records a day; compressing one took ${ms(store.compacted_ms)}`,
    ];
  },
};
// llmlint: ignore-end[boundary_inputs_validated]

const name = process.argv[2] ?? "";
const figure = Object.hasOwn(figures, name) ? figures[name] : undefined;
if (!figure) {
  console.error(
    `usage budget: ${JSON.stringify(name)} names no figure\nnext: pass one of ${Object.keys(figures).join(", ")}`,
  );
  process.exit(2);
}
try {
  if (!report(...figure())) throw new Error("ONEBUDGETSPEC_RESULT is missing");
} catch (error) {
  console.error(
    `usage budget: ${error.message}\nnext: run 'just nx run onevcs-usage-workload:budgets', which makes the telemetry and reads it`,
  );
  process.exitCode = 1;
}
