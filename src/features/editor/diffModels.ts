import type { editor } from "monaco-editor";

const attached = new WeakMap<editor.ITextModel, Set<() => void>>();

export function trackDiffModels(
  original: editor.ITextModel,
  modified: editor.ITextModel,
  detach: () => void,
) {
  const models = new Set([original, modified]);
  for (const model of models) {
    const views = attached.get(model) ?? new Set<() => void>();
    views.add(detach);
    attached.set(model, views);
  }
  return () => {
    for (const model of models) {
      const views = attached.get(model);
      views?.delete(detach);
      if (views?.size === 0) attached.delete(model);
    }
  };
}

export function disposeTextModel(model?: editor.ITextModel) {
  if (!model) return;
  // Close every diff using this model before Monaco starts emitting disposal events.
  for (const detach of attached.get(model) ?? []) detach();
  model.dispose();
}
