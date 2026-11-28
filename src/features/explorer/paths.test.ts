import { expect, test } from "vitest";
import { copyName, validateInlineName } from "./paths";

test("accepts nested names and rejects empty or traversal segments", () => {
  expect(validateInlineName("a/b/new.ts")).toBeUndefined();
  for (const value of [
    "",
    " ",
    ".",
    "..",
    "a/../b",
    "a//b",
    "/a",
    "a/",
    "a\\b",
    "a\0b",
  ]) {
    expect(validateInlineName(value)).toBeTruthy();
  }
  expect(validateInlineName("folder/file", true)).toBeTruthy();
  expect(validateInlineName(".env", true)).toBeUndefined();
});
test("copy suffixes precede the extension and preserve dotfiles", () => {
  expect(copyName("name.ext", 0)).toBe("name.ext");
  expect(copyName("name.ext", 1)).toBe("name copy.ext");
  expect(copyName("name.ext", 2)).toBe("name copy 2.ext");
  expect(copyName(".env", 1)).toBe(".env copy");
  expect(copyName("folder.name", 2, true)).toBe("folder.name copy 2");
});
