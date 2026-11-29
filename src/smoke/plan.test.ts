import { expect, test } from "vitest";
import { runSmokePlan, runSmokeStates } from "./plan";

test("executes each action only after the previous action finishes", async () => {
  const calls: string[] = [];
  const run = runSmokePlan(
    [{ command: "open" }, { waitForText: "ready" }],
    async ({ value }) => {
      calls.push(`start ${value}`);
      await Promise.resolve();
      calls.push(`done ${value}`);
    },
  );
  await run;
  expect(calls).toEqual([
    "start open",
    "done open",
    "start ready",
    "done ready",
  ]);
});

test("fails clearly on an unknown step", async () => {
  await expect(
    runSmokePlan([{ unsupported: "open" }], async () => {}),
  ).rejects.toThrow("Unknown or ambiguous smoke step 1: unsupported");
});

test("bounds a stalled step and aborts its signal", async () => {
  let signal: AbortSignal | undefined;
  await expect(
    runSmokePlan(
      [{ waitForText: "ready", timeoutMs: 5 }],
      async (_, current) => {
        signal = current;
        await new Promise(() => {});
      },
    ),
  ).rejects.toThrow("Smoke step 1 (waitForText): Error: Timed out");
  expect(signal?.aborted).toBe(true);
});

test("captures before interaction and continues after a failed state", async () => {
  const calls: string[] = [];
  const results = await runSmokeStates(
    [
      {
        name: "editor",
        before: [{ command: "open" }],
        after: [{ unsupported: "type" }],
      },
      { name: "terminal", before: [{ command: "show" }] },
    ],
    async ({ value }) => {
      calls.push(String(value));
    },
    async (name, failures) => {
      calls.push(`${name}: ${failures.length}`);
    },
  );
  expect(calls).toEqual([
    "open",
    "editor: 0",
    "editor-after: 1",
    "show",
    "terminal: 0",
  ]);
  expect(results[0].failures).toEqual([
    {
      step: "after",
      error: "Error: Unknown or ambiguous smoke step 1: unsupported",
    },
  ]);
  expect(results[1].failures).toEqual([]);
});
