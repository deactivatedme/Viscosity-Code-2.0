// The editor's view of co-editing. Kept free of Yjs so the editor does not load it
// outside a share.
import type { editor, IPosition } from "monaco-editor";
import type { ReadyDocument } from "../editor/documents";

export interface Identity {
  id: string;
  name: string;
  colour: number;
}

export type CollabPatch = Partial<
  Pick<
    ReadyDocument,
    "dirty" | "diskHash" | "encoding" | "hasBom" | "eol" | "external"
  >
> & { shared?: boolean };

export interface CollabHook {
  owns(path: string): boolean;
  dirty(path: string): boolean | undefined;
  attach(doc: ReadyDocument): void;
  detach(path: string): void;
  viewBound(view: editor.IStandaloneCodeEditor): () => void;
  save(path: string, force?: boolean): Promise<{ hash: string }>;
  cursorOf(path: string, participant: string): IPosition | null;
  canEdit(): boolean;
  /** Applies the current edit permission to bound editors. */
  refreshReadOnly(): void;
  dispose(): void;
}
