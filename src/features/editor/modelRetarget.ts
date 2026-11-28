import type { editor, Uri } from "monaco-editor";
import { createTextModel } from "./documents";

type Model = editor.ITextModel;
interface Snapshot {
  resource: Uri;
  elements: number[];
}
interface ResourceEdit {
  type: number;
  actual: {
    setModel?(model: Model): void;
    _editStackElementsMap?: Map<string, { setModel(model: Model): void }>;
  };
  strResource?: string;
  strResources: string[];
  resourceLabel?: string;
  resourceLabels: string[];
}
interface EditStack {
  strResource: string;
  resourceLabel: string;
  _past: ResourceEdit[];
  _future: ResourceEdit[];
}
interface MonacoModelInternals {
  _undoRedoService: {
    _editStacks: Map<string, EditStack>;
    getUriComparisonKey(uri: Uri): string;
  };
  getInitialUndoRedoSnapshot(): Snapshot | null;
  _overwriteInitialUndoRedoSnapshot(snapshot: Snapshot | null): void;
  _overwriteVersionId(version: number): void;
  _overwriteAlternativeVersionId(version: number): void;
}

// Monaco 0.58 has no public URI setter or undo-stack transfer API. Keep the
// adapter here so a Monaco upgrade has one place to verify against rename E2E.
export function retargetModel(
  monaco: typeof import("monaco-editor"),
  old: Model,
  path: string,
  language: string,
) {
  const previous = old as Model & MonacoModelInternals;
  const uri = monaco.Uri.file(path);
  const next = createTextModel(monaco, old.getValue(), language, uri) as Model &
    MonacoModelInternals;
  next.setEOL(old.getEOL() === "\r\n" ? 1 : 0);
  const { tabSize, insertSpaces, indentSize, trimAutoWhitespace } =
    old.getOptions();
  next.updateOptions({ tabSize, insertSpaces, indentSize, trimAutoWhitespace });
  const history = previous._undoRedoService;
  const oldKey = history.getUriComparisonKey(old.uri);
  const newKey = history.getUriComparisonKey(uri);
  const stack = history._editStacks.get(oldKey);
  if (stack) {
    history._editStacks.delete(oldKey);
    stack.strResource = newKey;
    stack.resourceLabel = path;
    for (const entry of [...stack._past, ...stack._future]) {
      const index = entry.strResources.indexOf(oldKey);
      if (index >= 0) {
        entry.strResources[index] = newKey;
        entry.resourceLabels[index] = path;
      }
      if (entry.type === 0) {
        entry.strResource = newKey;
        entry.resourceLabel = path;
        entry.actual.setModel?.(next);
      } else {
        const targets = entry.actual._editStackElementsMap;
        const edit = targets?.get(oldKey);
        if (targets && edit) {
          edit.setModel(next);
          targets.delete(oldKey);
          targets.set(newKey, edit);
        }
      }
    }
    history._editStacks.set(newKey, stack);
  }
  const snapshot = previous.getInitialUndoRedoSnapshot();
  next._overwriteInitialUndoRedoSnapshot(
    snapshot && { ...snapshot, resource: uri },
  );
  previous._overwriteInitialUndoRedoSnapshot(null);
  next._overwriteVersionId(old.getVersionId());
  next._overwriteAlternativeVersionId(old.getAlternativeVersionId());
  return next;
}
