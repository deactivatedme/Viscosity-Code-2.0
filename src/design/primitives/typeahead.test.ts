import { expect, test } from "vitest";
import { typeaheadMatch } from "./typeahead";

const labels = ["Compact", "Comfortable", "Spacious", "System"];
const label = (index: number) => labels[index];
const all = [0, 1, 2, 3];

test("a letter moves to the next match and repeats cycle", () => {
  expect(typeaheadMatch(all, label, 0, "s")).toBe(2);
  expect(typeaheadMatch(all, label, 2, "s")).toBe(3);
  expect(typeaheadMatch(all, label, 3, "ss")).toBe(2);
});

test("a typed prefix narrows from the current item", () => {
  expect(typeaheadMatch(all, label, 0, "comf")).toBe(1);
  expect(typeaheadMatch(all, label, 1, "comp")).toBe(0);
  expect(typeaheadMatch(all, label, 0, "x")).toBeUndefined();
});
