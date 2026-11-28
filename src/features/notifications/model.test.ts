import { expect, it } from "vitest";
import { shouldNotify } from "./model";

it("requires opt-in, background focus state, and the relevant event preference", () => {
  const settings = {
    enabled: true,
    onTurnFinished: true,
    onNeedsAttention: false,
  };
  expect(shouldNotify(settings, false, "finished")).toBe(true);
  expect(shouldNotify(settings, false, "failed")).toBe(true);
  expect(shouldNotify(settings, true, "finished")).toBe(false);
  expect(shouldNotify({ ...settings, enabled: false }, false, "finished")).toBe(
    false,
  );
  for (const kind of ["permission", "plan", "merge", "attention"] as const) {
    expect(shouldNotify(settings, false, kind)).toBe(false);
    expect(
      shouldNotify({ ...settings, onNeedsAttention: true }, false, kind),
    ).toBe(true);
    expect(
      shouldNotify({ ...settings, onNeedsAttention: true }, true, kind),
    ).toBe(false);
  }
});
