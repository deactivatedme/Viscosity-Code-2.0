import { create } from "zustand";
import type { editor, Uri } from "monaco-editor";
import type { HostError } from "../../host/connection";
import type { Groups } from "./groups";
import { getSetting } from "../settings/settingsStore";
import { newGroups } from "./groups";

export interface ReadyDocument {
  path: string;
  loadState: "ready";
  model: editor.ITextModel;
  languageId: string;
  languageName: string;
  encoding: string;
  hasBom: boolean;
  eol: "lf" | "crlf";
  diskHash: string | null;
  mtimeMs: number;
  savedVersionId: number;
  dirty: boolean;
  external: "modified" | "deleted" | null;
  /** Bound to a Codeshare document: edits are shared live with participants. */
  shared?: boolean;
}
export type Document =
  ReadyDocument | { path: string; loadState: "loading" | { error: HostError } };

export interface EditorStatus {
  line: number;
  column: number;
  selected: number;
  tabSize: number;
  spaces: boolean;
}

interface EditorState {
  layout: Groups;
  documents: ReadonlyMap<string, Document>;
  status: EditorStatus | null;
  images: ReadonlyMap<string, { width: number; height: number; size: number }>;
}
export const editorStore = create<EditorState>(() => ({
  layout: newGroups(),
  documents: new Map(),
  status: null,
  images: new Map(),
}));

export async function loadMonaco() {
  return (await import("./monacoRuntime")).monaco;
}

export function indentationOptions() {
  return {
    tabSize: getSetting("editor.tabSize"),
    insertSpaces: getSetting("editor.insertSpaces"),
    detect: getSetting("editor.detectIndentation"),
  };
}

export function applyIndentation(model: editor.ITextModel) {
  const { tabSize, insertSpaces, detect } = indentationOptions();
  if (detect) model.detectIndentation(insertSpaces, tabSize);
  else model.updateOptions({ tabSize, insertSpaces });
}

export function createTextModel(
  monaco: typeof import("monaco-editor"),
  content: string,
  languageId: string,
  uri?: Uri,
) {
  const model = monaco.editor.createModel(content, languageId, uri);
  model.updateOptions({
    bracketColorizationOptions: {
      enabled: false,
      independentColorPoolPerBracketType: false,
    },
  });
  return model;
}
