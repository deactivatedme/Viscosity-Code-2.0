import { expect, test } from "vitest";
import { editDocument, position } from "./positions";

test("uses UTF-16 columns on both sides of an astral character", () => {
  expect(position({ lineNumber: 1, column: 4 })).toEqual({
    line: 0,
    character: 3,
  });
  const edit = (start: number) => [
    {
      range: {
        start: { line: 0, character: start },
        end: { line: 0, character: 4 },
      },
      newText: "new",
    },
  ];
  expect(editDocument("a🌸b\r\n", edit(3))).toBe("a🌸new\r\n");
  expect(() => editDocument("a🌸b", edit(2))).toThrow(/surrogate pair/);
});
