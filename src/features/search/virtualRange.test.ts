import { expect, test } from "vitest";
import { virtualRange } from "../../design/primitives/virtualRange";
test("clips visible rows with overscan and keeps the range in bounds", () => {
  expect(virtualRange(1000, 24, 240, 100)).toEqual({ start: 6, end: 19 });
  expect(virtualRange(3, 24, 0, 800)).toEqual({ start: 0, end: 3 });
  expect(virtualRange(3, 24, 500, 30)).toEqual({ start: 3, end: 3 });
});
