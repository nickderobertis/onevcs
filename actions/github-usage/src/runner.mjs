// The runner's side of both entry points: what it tells an action, and what it is told.
import { appendFileSync } from "node:fs";

/** The runner variable `name`, which has to be set. */
export function variable(name) {
  const value = process.env[name];
  if (!value) throw new Error(`${name} is not set`);
  return value;
}

/** Writes `line` to the command file the runner named in `file`. */
export function tell(file, line) {
  if (/[\r\n]/.test(line)) throw new Error(`${JSON.stringify(line)} is more than one line`);
  appendFileSync(variable(file), `${line}\n`);
}

export function warn(message) {
  const escaped = message.replaceAll("%", "%25").replaceAll("\r", "%0D").replaceAll("\n", "%0A");
  process.stdout.write(`::warning::github-usage: ${escaped}\n`);
}

/**
 * Runs `step`, and answers undefined and warns where it fails. `operation` is what it does,
 * as it reads after "could not".
 */
export async function attempt(operation, step) {
  try {
    return await step();
  } catch (error) {
    // fetch says only "fetch failed", and why in the cause.
    const why = [error?.message ?? String(error), error?.cause?.message].filter(Boolean).join(": ");
    warn(`could not ${operation}: ${why}`);
    return undefined;
  }
}

function end() {
  // A pipe is written asynchronously on Windows, so the exit waits for what was said.
  process.stdout.write("", () => process.exit(0));
}

/** Runs an entry point to an exit of 0, whatever becomes of it. */
export async function enter(entry) {
  for (const event of ["uncaughtException", "unhandledRejection"])
    process.on(event, (error) => {
      warn(`could not finish: ${error?.message ?? error}`);
      end();
    });
  await attempt("finish", entry);
  end();
}
