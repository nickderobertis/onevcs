// Which instance of its job this is.
import { createHash } from "node:crypto";

const NUMBER = /^\d+$/;

/**
 * What `ci.instance` says of this job: its check run where the runner gives one, else its
 * place in the matrix and a hash of its values, else nothing for a job with no matrix.
 */
export function instance({ INPUT_CHECK_RUN_ID: checkRun, INPUT_JOB_INDEX: index, INPUT_MATRIX: matrix }) {
  if (NUMBER.test(checkRun ?? "")) return `c${checkRun}`;
  const values = JSON.parse(matrix || "null");
  if (values === null) return "";
  if (typeof values !== "object" || Array.isArray(values)) throw new Error("the runner gave a matrix that is no object");
  if (!NUMBER.test(index ?? "")) throw new Error("the runner gave a matrix and no strategy.job-index");
  const hash = createHash("sha256").update(JSON.stringify(values)).digest("hex");
  return `m${index}-${hash.slice(0, 8)}`;
}
