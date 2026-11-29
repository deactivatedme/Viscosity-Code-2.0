const actions = [
  "command",
  "delayMs",
  "click",
  "clickIfVisible",
  "openFile",
  "typeInEditor",
  "typeInTerminal",
  "typeInChat",
  "waitForSelector",
  "waitForText",
  "setSetting",
] as const;

export type Action = (typeof actions)[number];
export type Step = { action: Action; value: unknown; selector?: string };

class SmokeStepError extends Error {
  constructor(
    public readonly step: string,
    cause: unknown,
  ) {
    super(`Smoke step ${step}: ${String(cause)}`, { cause });
  }
}

export async function runSmokePlan(
  plan: unknown,
  perform: (step: Step, signal: AbortSignal) => Promise<void>,
) {
  if (!Array.isArray(plan) || plan.length === 0)
    throw new Error("Smoke plan must be a nonempty array of steps");
  for (const [index, raw] of plan.entries()) {
    if (!raw || typeof raw !== "object" || Array.isArray(raw))
      throw new Error(`Step ${index + 1} must be an object`);
    const keys = Object.keys(raw).filter(
      (key) => key !== "timeoutMs" && key !== "selector",
    );
    if (keys.length !== 1 || !actions.includes(keys[0] as Action))
      throw new Error(
        `Unknown or ambiguous smoke step ${index + 1}: ${keys.join(", ")}`,
      );
    const action = keys[0] as Action;
    const timeout = raw.timeoutMs ?? 60_000;
    if (!Number.isInteger(timeout) || timeout < 1 || timeout > 120_000)
      throw new Error(`Invalid timeout for smoke step ${index + 1}`);
    if (raw.selector !== undefined && typeof raw.selector !== "string")
      throw new Error(`Invalid selector for smoke step ${index + 1}`);
    const step = {
      action,
      value: raw[action] as unknown,
      selector: raw.selector as string | undefined,
    };
    const controller = new AbortController();
    let timer: ReturnType<typeof setTimeout> | undefined;
    try {
      await Promise.race([
        perform(step, controller.signal),
        new Promise<void>((_, reject) => {
          timer = setTimeout(() => reject(new Error("Timed out")), timeout);
        }),
      ]);
    } catch (error) {
      throw new SmokeStepError(`${index + 1} (${action})`, error);
    } finally {
      clearTimeout(timer);
      controller.abort();
    }
  }
}

export type SmokeFailure = { step: string; error: string };
type SmokeState = { name: string; before: unknown; after?: unknown };

export async function runSmokeStates(
  states: unknown,
  perform: Parameters<typeof runSmokePlan>[1],
  capture: (name: string, failures: SmokeFailure[]) => Promise<void>,
) {
  if (!Array.isArray(states) || !states.length)
    throw new Error("Expected a nonempty list of smoke states");
  const names = new Set<string>();
  for (const state of states as SmokeState[]) {
    if (
      !state ||
      typeof state.name !== "string" ||
      !/^[a-z0-9-]{1,58}$/.test(state.name)
    )
      throw new Error("Invalid smoke state name");
    for (const name of [
      state.name,
      ...(state.after ? [`${state.name}-after`] : []),
    ]) {
      if (names.has(name)) throw new Error(`Duplicate smoke mark: ${name}`);
      names.add(name);
    }
  }
  const results = [];
  for (const { name, before, after } of states as SmokeState[]) {
    const failures: SmokeFailure[] = [];
    const record = async (step: string, run: () => Promise<void>) => {
      try {
        await run();
      } catch (error) {
        failures.push({
          step:
            error instanceof SmokeStepError ? `${step} ${error.step}` : step,
          error: String(error),
        });
      }
    };
    await record("before", () => runSmokePlan(before, perform));
    await record(name, () => capture(name, [...failures]));
    if (after) {
      if (!failures.length)
        await record("after", () => runSmokePlan(after, perform));
      await record(`${name}-after`, () =>
        capture(`${name}-after`, [...failures]),
      );
    }
    results.push({ name, failures });
  }
  return results;
}
