import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { HostError } from "./connection";
import { backoffDelay, describeRetry, restarted, retry } from "./reconnect";
import type { RetryStatus } from "./reconnect";
import type { HelloResult } from "../protocol/generated/HelloResult";

beforeEach(() => vi.useFakeTimers());
afterEach(() => vi.useRealTimers());

/** A `retry` whose attempts fail with `failures` in turn, then succeed. */
function harness(failures: unknown[], fatal?: (error: unknown) => boolean) {
  const seen: RetryStatus[] = [];
  let attempts = 0;
  const loop = retry({
    reason: "Connection closed",
    attempt: () => {
      const failure = failures[attempts++];
      return failure === undefined
        ? Promise.resolve()
        : Promise.reject(failure);
    },
    fatal,
    onStatus: (status) => seen.push(status),
    random: () => 0,
  });
  return { seen, loop, attempts: () => attempts };
}

test("backoff doubles from one second, is capped at thirty and adds jitter", () => {
  expect(
    [0, 1, 2, 3, 4, 5, 6, 40].map((n) => backoffDelay(n, () => 0)),
  ).toEqual([1000, 2000, 4000, 8000, 16000, 30000, 30000, 30000]);
  expect(backoffDelay(0, () => 0.999)).toBe(1399);
  expect(backoffDelay(9, () => 0.5)).toBe(30200);
});

test("waits before the first attempt and backs off after each failure", async () => {
  const { seen, attempts } = harness([
    new HostError("unavailable", "Connection refused"),
    new HostError("timeout", "Timed out"),
  ]);
  expect(seen).toEqual([
    { phase: "waiting", attempt: 1, delayMs: 1000, error: "Connection closed" },
  ]);
  await vi.advanceTimersByTimeAsync(999);
  expect(attempts()).toBe(0);
  await vi.advanceTimersByTimeAsync(1);
  expect(attempts()).toBe(1);
  await vi.advanceTimersByTimeAsync(2000);
  await vi.advanceTimersByTimeAsync(4000);
  expect(attempts()).toBe(3);
  expect(seen.slice(1)).toEqual([
    { phase: "trying", attempt: 1, error: "Connection closed" },
    {
      phase: "waiting",
      attempt: 2,
      delayMs: 2000,
      error: "Connection refused",
    },
    { phase: "trying", attempt: 2, error: "Connection refused" },
    { phase: "waiting", attempt: 3, delayMs: 4000, error: "Timed out" },
    { phase: "trying", attempt: 3, error: "Timed out" },
  ]);
  // Connected: nothing is scheduled and nothing more is reported.
  await vi.advanceTimersByTimeAsync(120_000);
  expect(attempts()).toBe(3);
  expect(seen).toHaveLength(6);
});

test("now() skips the wait, and a call during an attempt runs one more", async () => {
  let release: (() => void) | undefined;
  let attempts = 0;
  const seen: RetryStatus[] = [];
  const loop = retry({
    reason: "Connection closed",
    attempt: () =>
      new Promise<void>((_, reject) => {
        attempts++;
        release = () => reject(new Error("still down"));
      }),
    onStatus: (status) => seen.push(status),
    random: () => 0,
  });
  loop.now();
  expect(attempts).toBe(1);
  loop.now();
  loop.now();
  expect(attempts).toBe(1);
  release?.();
  await vi.advanceTimersByTimeAsync(0);
  // The state changed while the first attempt ran, so one more starts without waiting.
  expect(attempts).toBe(2);
  release?.();
  await vi.advanceTimersByTimeAsync(0);
  expect(attempts).toBe(2);
  expect(seen.at(-1)).toEqual({
    phase: "waiting",
    attempt: 3,
    delayMs: 4000,
    error: "still down",
  });
  loop.stop();
});

test("a fatal failure stops the schedule until now() is called", async () => {
  class Closed extends Error {}
  const { seen, loop, attempts } = harness(
    [new Closed("SSH connection is closed")],
    (error) => error instanceof Closed,
  );
  await vi.advanceTimersByTimeAsync(1000);
  expect(seen.at(-1)).toEqual({
    phase: "stopped",
    error: "SSH connection is closed",
  });
  await vi.advanceTimersByTimeAsync(120_000);
  expect(attempts()).toBe(1);
  loop.now();
  await vi.advanceTimersByTimeAsync(0);
  expect(attempts()).toBe(2);
});

test("stop() cancels the wait and ignores an attempt that was in flight", async () => {
  const waiting = harness([new Error("down"), new Error("down")]);
  waiting.loop.stop();
  await vi.advanceTimersByTimeAsync(120_000);
  expect(waiting.attempts()).toBe(0);

  const flying = harness([new Error("down")]);
  await vi.advanceTimersByTimeAsync(1000);
  expect(flying.attempts()).toBe(1);
  flying.loop.stop();
  flying.loop.now();
  await vi.advanceTimersByTimeAsync(120_000);
  expect(flying.attempts()).toBe(1);
});

test("describes each phase without claiming a connection", () => {
  expect(describeRetry({ phase: "trying", attempt: 2, error: "x" })).toBe(
    "Reconnecting now (attempt 2).",
  );
  expect(
    describeRetry({ phase: "waiting", attempt: 3, delayMs: 4200, error: "x" }),
  ).toBe("Reconnecting automatically. Attempt 3 starts in about 4 s.");
  expect(describeRetry({ phase: "stopped", error: "x" })).toBe(
    "Automatic reconnection stopped.",
  );
});

test("a restart is reported only when both instance ids are known and differ", () => {
  const hello = (instanceId: string | null) => ({ instanceId }) as HelloResult;
  expect(restarted(hello("a"), hello("a"))).toBe(false);
  expect(restarted(hello("a"), hello("b"))).toBe(true);
  expect(restarted(hello(null), hello("b"))).toBe(false);
  expect(restarted(hello("a"), hello(null))).toBe(false);
  expect(restarted(undefined, hello("b"))).toBe(false);
});
