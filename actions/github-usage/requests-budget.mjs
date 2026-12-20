// Report the one registered budget's figure from what test/action.test.mjs kept; nothing is
// measured here. onebudgetspec judges the figure.
import { readFileSync } from "node:fs";
import { report } from "@onebudgetspec/sdk";

try {
  // llmlint: ignore[boundary_inputs_validated] The action test writes this record and onebudgetspec owns the numeric result and threshold checks, as for the other budgets read from a journey's record.
  const { cases } = JSON.parse(readFileSync(new URL("../../target/budget-records/usage-action.json", import.meta.url), "utf8"));
  if (cases.length === 0) throw new Error("the action test recorded no case");
  const counts = cases.map(({ added }) => Object.values(added).reduce((total, asked) => total + asked.length, 0));
  const detail = cases.map(({ case: name, calls, added }) => {
    const phases = Object.entries(added).map(([phase, asked]) =>
      [`${phase} ${asked.length}`, ...asked].join(" "),
    );
    return `${name} (${calls} calls of its own): ${phases.join(", ")}`;
  });
  if (!report(Math.max(...counts), detail.join("; "))) throw new Error("ONEBUDGETSPEC_RESULT is missing");
} catch (error) {
  console.error(`usage action budget: ${error.message}\nnext: run 'just nx run onevcs-usage-action:budgets', which makes the record and reads it`);
  process.exitCode = 1;
}
