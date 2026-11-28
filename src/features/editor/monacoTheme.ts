import { alphaHex } from "../background/colors";
import type { editor } from "monaco-editor";
import type { Theme } from "../../design/theme";

export function monacoTheme(
  theme: Theme,
  opacity?: number,
): editor.IStandaloneThemeData {
  const c = theme.colors;
  const background =
    opacity === undefined ? c["bg-0"] : alphaHex(c["bg-0"], opacity);
  const syntax = Object.entries(theme.syntax).map(([token, color]) => ({
    token,
    foreground: color.replace(/^#/, ""),
    ...(token === "comment" ? { fontStyle: "italic" } : {}),
  }));
  const hex = (color: string) =>
    /^#[a-f0-9]{6}$/i.test(color) ? color + "24" : color;
  return {
    base: theme.type === "dark" ? "vs-dark" : "vs",
    inherit: true,
    rules: syntax,
    colors: {
      "editor.background": background,
      "editor.foreground": c["fg-1"],
      "editor.lineHighlightBackground": c["bg-1"],
      "editor.selectionBackground": c.selection,
      "editorLineNumber.foreground": c["fg-3"],
      "editorLineNumber.activeForeground": c["fg-1"],
      "editorCursor.foreground": c["fg-0"],
      "editorIndentGuide.background1": c["line-1"],
      "editorIndentGuide.activeBackground1": c["line-2"],
      "editorWidget.background": c["bg-1"],
      "editorWidget.border": c["line-2"],
      "input.background": c["bg-2"],
      "list.activeSelectionBackground": c["bg-4"],
      "list.hoverBackground": c["bg-3"],
      "scrollbarSlider.background": c["bg-4"],
      "scrollbarSlider.hoverBackground": c["fg-3"],
      "scrollbarSlider.activeBackground": c["fg-3"],
      "editorGutter.background": background,
      "minimap.background": background,
      focusBorder: c.focus,
      "diffEditor.insertedTextBackground": hex(c.ok),
      "diffEditor.removedTextBackground": hex(c.err),
      "diffEditor.insertedLineBackground": hex(c.ok),
      "diffEditor.removedLineBackground": hex(c.err),
    },
  };
}
