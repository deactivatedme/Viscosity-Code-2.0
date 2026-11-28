import { expect, it } from "vitest";
import { contrast, hex } from "./colors";

it("calculates WCAG contrast for opaque and alpha colors", () => {
  expect(contrast("#000", "#fff")).toBeCloseTo(21);
  expect(contrast("#ff55ff", "#ff55ff")).toBe(1);
  expect(contrast("rgba(0,0,0,0.5)", "#fff")).toBeLessThan(4.5);
  expect(contrast("not a color", "#fff")).toBeUndefined();
  expect(hex("rgba(1,2,3,0.5)")).toBe("#01020380");
});
