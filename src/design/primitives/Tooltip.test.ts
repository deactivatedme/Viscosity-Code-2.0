// @vitest-environment jsdom
import { afterEach, expect, test, vi } from "vitest";
import { TooltipTimer, tooltipDelayMs } from "./Tooltip";

afterEach(() => vi.useRealTimers());

test("tooltips wait 400ms, then open instantly on adjacent triggers", () => {
  vi.useFakeTimers();
  const shown: (string | null)[] = [];
  const timer = new TooltipTimer((target) => shown.push(target?.id ?? null));
  const first = Object.assign(document.createElement("button"), { id: "a" });
  const second = Object.assign(document.createElement("button"), { id: "b" });
  timer.enter(first, 0);
  vi.advanceTimersByTime(tooltipDelayMs - 1);
  expect(shown).toEqual([]);
  vi.advanceTimersByTime(1);
  expect(shown).toEqual(["a"]);
  timer.leave(Date.now(), true);
  timer.enter(second, Date.now() + 50);
  expect(shown).toEqual(["a", null, "b"]);
  timer.cancel();
  timer.enter(first, Date.now() + 5000);
  expect(shown.at(-1)).toBe(null);
});
