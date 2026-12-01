import type { HelloResult } from "../protocol/generated/HelloResult";
import { HostError } from "./connection";

export type RetryStatus =
  | { phase: "trying"; attempt: number; error: string }
  | { phase: "waiting"; attempt: number; delayMs: number; error: string }
  /** The cause cannot go away by itself; `now()` starts again. */
  | { phase: "stopped"; error: string };

/** One second doubling to thirty, plus up to 400 ms so clients do not retry in step. */
export function backoffDelay(
  attempt: number,
  random: () => number = Math.random,
) {
  return (
    Math.min(30_000, 1000 * 2 ** Math.min(attempt, 5)) +
    Math.floor(random() * 400)
  );
}

/**
 * Runs `attempt` until it resolves, waiting `backoffDelay` after each rejection. The first
 * attempt also waits, so the far side can notice the loss it is about to be asked about.
 */
export function retry(options: {
  /** Why the connection is being re-established, shown until an attempt reports more. */
  reason: string;
  attempt(): Promise<void>;
  fatal?(error: unknown): boolean;
  onStatus(status: RetryStatus): void;
  random?: () => number;
}) {
  let failures = 0;
  let error = options.reason;
  let timer: ReturnType<typeof setTimeout> | undefined;
  let running = false;
  let again = false;
  let done = false;

  function wait() {
    const delayMs = backoffDelay(failures, options.random);
    options.onStatus({
      phase: "waiting",
      attempt: failures + 1,
      delayMs,
      error,
    });
    timer = setTimeout(() => void run(), delayMs);
  }
  async function run() {
    if (done) return;
    if (running) {
      again = true;
      return;
    }
    clearTimeout(timer);
    running = true;
    let cause: unknown;
    do {
      again = false;
      options.onStatus({ phase: "trying", attempt: failures + 1, error });
      try {
        await options.attempt();
        done = true;
      } catch (failure) {
        cause = failure;
        error = HostError.from(failure).message;
        failures++;
      }
      // `now()` during an attempt means its answer may already be out of date.
    } while (again && !done);
    running = false;
    if (done) return;
    if (options.fatal?.(cause)) options.onStatus({ phase: "stopped", error });
    else wait();
  }
  wait();
  return {
    /** Try immediately: something changed that may let the next attempt succeed. */
    now: () => void run(),
    stop() {
      done = true;
      clearTimeout(timer);
    },
  };
}
export type Retry = ReturnType<typeof retry>;

export function describeRetry(status: RetryStatus) {
  switch (status.phase) {
    case "trying":
      return `Reconnecting now (attempt ${status.attempt}).`;
    case "waiting":
      return `Reconnecting automatically. Attempt ${status.attempt} starts in about ${Math.max(1, Math.round(status.delayMs / 1000))} s.`;
    case "stopped":
      return "Automatic reconnection stopped.";
  }
}

/**
 * True only when both sides of a reconnect named an instance and the names differ: the
 * service restarted, so turns that were running did not continue. An unknown instance
 * (an older host) says nothing either way.
 */
export function restarted(before: HelloResult | undefined, after: HelloResult) {
  return (
    !!before?.instanceId &&
    !!after.instanceId &&
    before.instanceId !== after.instanceId
  );
}
