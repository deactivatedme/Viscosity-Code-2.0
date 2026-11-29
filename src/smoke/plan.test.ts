import { expect, test } from "vitest";
import { runSmokePlan } from "./plan";

test("executes each action only after the previous action finishes", async () => {
  const calls: string[] = [];
  const run = runSmokePlan(
    [{ command: "open" }, { mark: "ready" }],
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
    runSmokePlan([{ mark: "ready", timeoutMs: 5 }], async (_, current) => {
      signal = current;
      await new Promise(() => {});
    }),
  ).rejects.toThrow("Smoke step 1 (mark): Error: Timed out");
  expect(signal?.aborted).toBe(true);
});
