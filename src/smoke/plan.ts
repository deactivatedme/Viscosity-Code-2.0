const actions = [
  "command",
  "click",
  "clickIfVisible",
  "openFile",
  "typeInEditor",
  "typeInTerminal",
  "typeInChat",
  "waitForSelector",
  "waitForText",
  "setSetting",
  "mark",
] as const;

export type Action = (typeof actions)[number];
export type Step = { action: Action; value: unknown; selector?: string };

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
      throw new Error(`Smoke step ${index + 1} (${action}): ${String(error)}`, {
        cause: error,
      });
    } finally {
      clearTimeout(timer);
      controller.abort();
    }
  }
}
