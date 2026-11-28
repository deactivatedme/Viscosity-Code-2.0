import type { LspRange } from "./generated/LspRange";
import type { JsonValue } from "./generated/serde_json/JsonValue";

export type LspMarkup =
  string | { kind?: string; language?: string; value: string };
export type LspLocation =
  | { uri: string; range: LspRange }
  | {
      targetUri: string;
      targetRange: LspRange;
      targetSelectionRange: LspRange;
    };
export type LspTextEdit = { range: LspRange; newText: string };

export type LspCompletionItem = {
  label: string;
  kind?: number;
  documentation?: LspMarkup;
  detail?: string;
  insertText?: string;
  insertTextFormat?: number;
  sortText?: string;
  filterText?: string;
  commitCharacters?: string[];
  additionalTextEdits?: LspTextEdit[];
  textEdit?:
    LspTextEdit | { newText: string; insert: LspRange; replace: LspRange };
  /** Opaque server-supplied data returned unchanged for completion resolution. */
  data?: JsonValue;
};

export type LspCompletions =
  LspCompletionItem[] | { isIncomplete?: boolean; items: LspCompletionItem[] };
export type LspHover = { contents: LspMarkup | LspMarkup[]; range?: LspRange };
export type LspSignature = {
  signatures: {
    label: string;
    documentation?: LspMarkup;
    parameters?: {
      label: string | [number, number];
      documentation?: LspMarkup;
    }[];
    activeParameter?: number;
  }[];
  activeSignature?: number;
  activeParameter?: number;
};
export type LspSymbol = {
  name: string;
  kind: number;
  range?: LspRange;
  selectionRange?: LspRange;
  children?: LspSymbol[];
  location?: { uri: string; range: LspRange };
};
export type LspRenameLocation =
  | LspRange
  | { range: LspRange; placeholder: string }
  | { defaultBehavior: true };
export type LspWorkspaceEdit = {
  changes?: Record<string, LspTextEdit[]>;
  documentChanges?: (
    | {
        textDocument: { uri: string; version?: number | null };
        edits: LspTextEdit[];
      }
    | { kind: string }
  )[];
};
