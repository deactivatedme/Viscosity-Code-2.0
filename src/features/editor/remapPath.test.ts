import { expect, test } from "vitest";
import { remapPath } from "./remapPath";

test("retargets exact paths and descendants without touching siblings", () => {
  expect(remapPath("/work/a", "/work/b", "/work/a")).toBe("/work/b");
  expect(remapPath("/work/a", "/work/b", "/work/a/deep/f.ts")).toBe(
    "/work/b/deep/f.ts",
  );
  expect(remapPath("/work/a", "/work/b", "/work/ab")).toBe("/work/ab");
  expect(remapPath("C:\\a", "C:\\b", "C:\\a\\file")).toBe("C:\\b\\file");
});
