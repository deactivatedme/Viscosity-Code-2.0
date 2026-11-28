import { expect, test } from "vitest";
import {
  appendMatches,
  emptyResults,
  resultRows,
  stepMatch,
  toggleFile,
} from "./searchModel";
import { parseQuickOpen } from "./quickOpenQuery";

test("groups streaming matches, collapses and traverses the visible matches", () => {
  const fixture = (path: string) => ({
    searchId: "s",
    path,
    relativePath: path,
    matches: [
      {
        line: 1,
        startColumn: 1,
        endColumn: 2,
        preview: "a",
        previewMatchStart: 0,
        previewMatchEnd: 1,
      },
    ],
  });
  const results = appendMatches(
    appendMatches(emptyResults(), fixture("b")),
    fixture("a"),
  );
  expect(results.count).toBe(2);
  const rows = resultRows(results);
  expect(rows.map((row) => row.file.path)).toEqual(["a", "a", "b", "b"]);
  expect(stepMatch(rows, null, -1)?.file.path).toBe("b");
  expect(stepMatch(rows, "a:1:1:2", 1)?.file.path).toBe("b");
  expect(
    stepMatch(resultRows(toggleFile(results, "b")), "a:1:1:2", 1)?.file.path,
  ).toBe("a");
});

test("quick open accepts line and column suffixes", () => {
  expect(parseQuickOpen(" src/file:12:3 ")).toEqual({
    name: "src/file",
    line: 12,
    column: 3,
  });
  expect(parseQuickOpen("name:5")).toEqual({
    name: "name",
    line: 5,
    column: 1,
  });
  expect(parseQuickOpen("name:letters")).toEqual({ name: "name:letters" });
});
