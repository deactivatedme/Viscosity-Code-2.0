import { expect, test } from "vitest";
import { origin, place } from "./position";

const viewport = { width: 1000, height: 800 };
const size = { width: 200, height: 300 };

test("places below the anchor with the 8px offset", () => {
  const placed = place(
    { left: 100, top: 100, width: 80, height: 30 },
    size,
    viewport,
  );
  expect(placed).toMatchObject({ x: 100, y: 138, side: "bottom" });
});

test("flips to the side with more room and shifts into the viewport", () => {
  const placed = place(
    { left: 900, top: 700, width: 80, height: 30 },
    size,
    viewport,
  );
  expect(placed.side).toBe("top");
  expect(placed.y).toBe(700 - 8 - 300);
  expect(placed.x).toBe(1000 - 8 - 200);
  expect(origin("top", "bottom-start")).toBe("left bottom");
});

test("keeps clear of a reserved top inset such as the title bar", () => {
  const placed = place(
    { left: 100, top: 200, width: 80, height: 30 },
    { width: 200, height: 600 },
    viewport,
    "top-start",
    8,
    8,
    40,
  );
  expect(placed.side).toBe("bottom");
  expect(placed.y).toBeGreaterThanOrEqual(48);
});
