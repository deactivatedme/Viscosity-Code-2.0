import { expect, test } from "vitest";
import { fuzzy } from "./fuzzy";

test("matches subsequences with indices and ignores impossible matches", () => {
  expect(fuzzy("fb", "File: Build")?.indices).toEqual([0, 6]);
  expect(fuzzy("fb", "fooBar")?.indices).toEqual([0, 3]);
  expect(fuzzy("bf", "fooBar")).toBeUndefined();
  expect(fuzzy("", "text")).toEqual({ score: 0, indices: [] });
});

test("rewards consecutive, word-boundary, camel-case and compact matches", () => {
  expect(fuzzy("ab", "Ab")?.score).toBeGreaterThan(
    fuzzy("ab", "a---b")?.score ?? Infinity,
  );
  expect(fuzzy("fb", "fooBar")?.score).toBeGreaterThan(
    fuzzy("fb", "foobars")?.score ?? Infinity,
  );
  expect(fuzzy("abc", "abc")?.score).toBeGreaterThan(
    fuzzy("abc", "abc trailing")?.score ?? Infinity,
  );
});
