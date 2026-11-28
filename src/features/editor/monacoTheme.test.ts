import { expect, test } from "vitest";
import ink from "../../design/themes/ink.json";
import paper from "../../design/themes/paper.json";
import type { Theme } from "../../design/theme";
import { monacoTheme } from "./monacoTheme";

test("maps syntax, editor surfaces, and translucent diff colors", () => {
  const mapped = monacoTheme(ink as Theme);
  expect(mapped.base).toBe("vs-dark");
  expect(mapped.rules).toContainEqual({
    token: "comment",
    foreground: ink.syntax.comment.slice(1),
    fontStyle: "italic",
  });
  expect(mapped.rules).toContainEqual({
    token: "keyword",
    foreground: ink.syntax.keyword.slice(1),
  });
  expect(mapped.colors["editor.background"]).toBe(ink.colors["bg-0"]);
  expect(mapped.colors["editorIndentGuide.activeBackground1"]).toBe(
    ink.colors["line-2"],
  );
  expect(mapped.colors["diffEditor.insertedLineBackground"]).toBe(
    ink.colors.ok + "24",
  );
  expect(monacoTheme(paper as Theme).base).toBe("vs");
});
