import { writeSync } from "node:fs";
import { rm } from "node:fs/promises";
import { format } from "node:util";

// Playwright intercepts console output from global hooks.
export function reportTeardown(message: unknown) {
  writeSync(2, format(message) + "\n");
}

type CleanupStep = {
  label: string;
  run(): Promise<unknown>;
};

export async function cleanupFixture(
  dir: string,
  resources: CleanupStep[],
  verbose = false,
) {
  const failures: Error[] = [];
  const step = async ({ label, run }: CleanupStep) => {
    if (verbose) reportTeardown(`[e2e teardown] starting ${label}`);
    try {
      await run();
      if (verbose) reportTeardown(`[e2e teardown] finished ${label}`);
    } catch (cause) {
      const error = new Error(`[e2e teardown] ${label} failed`, { cause });
      reportTeardown(error);
      failures.push(error);
    }
  };

  for (const resource of resources) await step(resource);
  // If a process could not be stopped, keep its files and report their location.
  if (failures.length === 0) {
    await step({
      label: `remove fixture directory ${dir}`,
      run: () => rm(dir, { recursive: true, force: true }),
    });
  } else {
    reportTeardown(`[e2e teardown] preserved fixture directory ${dir}`);
  }
  if (failures.length)
    throw new AggregateError(failures, `E2E teardown failed for ${dir}`);
}
