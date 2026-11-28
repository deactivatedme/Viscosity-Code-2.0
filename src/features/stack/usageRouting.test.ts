import { expect, it } from "vitest";
import { axis, compact, quantity, usd } from "./usageModel";
import {
  addOverride,
  defaultPolicy,
  limitValue,
  move,
  removeOverride,
} from "./routingModel";

it("produces three bounded chart ticks and displays unavailable metrics distinctly from zero", () => {
  expect(axis(0)).toEqual({ max: 2, ticks: [0, 1, 2] });
  expect(axis(8700)).toEqual({ max: 10000, ticks: [0, 5000, 10000] });
  expect(compact(1000)).toBe("1K");
  expect(quantity(null)).toBe("Unavailable");
  expect(quantity(0)).toBe("0");
  expect(usd(null)).toBe("Unavailable");
  expect(usd(0.000001)).toBe("$0.000001");
});
it("edits only the chosen routing list and validates spending amounts", () => {
  const updated = addOverride(defaultPolicy, "chat", "claude");
  expect(addOverride(updated, "chat", "claude")).toBe(updated);
  expect(
    removeOverride(updated, "chat", "claude").perTask.chat,
  ).toBeUndefined();
  expect(move(["a", "b", "c"], "b", -1)).toEqual(["b", "a", "c"]);
  expect(move(["a", "b"], "a", -1)).toEqual(["a", "b"]);
  expect(limitValue("")).toBeNull();
  expect(limitValue("0.000001")).toBe(0.000001);
  expect(() => limitValue("-1")).toThrow("nonnegative");
});
