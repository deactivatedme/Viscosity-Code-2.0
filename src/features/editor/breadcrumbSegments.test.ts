import { expect, test } from "vitest";
import { breadcrumbSegments } from "./breadcrumbSegments";

test("computes workspace-relative breadcrumb labels and navigation directories", () => {
  expect(breadcrumbSegments("/work", "/work/src/lib/main.ts")).toEqual([
    { name: "src", path: "/work/src", directory: "/work/src", last: false },
    {
      name: "lib",
      path: "/work/src/lib",
      directory: "/work/src/lib",
      last: false,
    },
    {
      name: "main.ts",
      path: "/work/src/lib/main.ts",
      directory: "/work/src/lib",
      last: true,
    },
  ]);
  expect(breadcrumbSegments("C:\\work", "C:\\work\\main.ts")[0]).toMatchObject({
    directory: "C:\\work",
    last: true,
  });
  expect(breadcrumbSegments("/work", "/workspace/main.ts")).toEqual([]);
});
