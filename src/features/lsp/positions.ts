import type { IPosition, IRange } from "monaco-editor";
import type { LspPosition } from "../../protocol/generated/LspPosition";
import type { LspRange } from "../../protocol/generated/LspRange";

export function position(value: IPosition): LspPosition {
  // Both Monaco and the negotiated LSP encoding count UTF-16 code units.
  return { line: value.lineNumber - 1, character: value.column - 1 };
}

export function range(value: LspRange): IRange {
  return {
    startLineNumber: value.start.line + 1,
    startColumn: value.start.character + 1,
    endLineNumber: value.end.line + 1,
    endColumn: value.end.character + 1,
  };
}

export interface TextEdit {
  range: LspRange;
  newText: string;
}

export function editDocument(content: string, edits: readonly TextEdit[]) {
  const starts = [0];
  for (const match of content.matchAll(/\r\n|\n|\r/g))
    starts.push(match.index + match[0].length);
  function offset(value: LspPosition) {
    const start = starts[value.line],
      next = starts[value.line + 1];
    if (
      start === undefined ||
      value.character < 0 ||
      !Number.isInteger(value.character)
    )
      throw new Error("Language server returned an invalid edit position.");
    const length =
      next === undefined
        ? content.length - start
        : next - start - (content.slice(next - 2, next) === "\r\n" ? 2 : 1);
    if (value.character > length)
      throw new Error("Language server returned an edit outside the document.");
    const index = start + value.character;
    const character = content.charCodeAt(index);
    if (character >= 0xdc00 && character <= 0xdfff)
      throw new Error(
        "Language server returned an edit inside a UTF-16 surrogate pair.",
      );
    return index;
  }
  const ordered = edits
    .map((edit) => ({
      start: offset(edit.range.start),
      end: offset(edit.range.end),
      newText: edit.newText,
    }))
    .sort((a, b) => b.start - a.start || b.end - a.end);
  let previous = content.length;
  for (const item of ordered) {
    if (item.end > previous || item.end < item.start)
      throw new Error(
        "Language server returned overlapping or reversed edits.",
      );
    content =
      content.slice(0, item.start) + item.newText + content.slice(item.end);
    previous = item.start;
  }
  return content;
}
