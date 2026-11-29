import { runCommand } from "../../shell/commands";
import { useLayoutEffect, useRef, useState } from "react";
import type { editor } from "monaco-editor";
import { setContext } from "../../shell/contexts";
import { showError } from "../../shell/toasts";
import { getSetting, settingsStore } from "../settings/settingsStore";
import { describeTab } from "./tabs";
import { trackDiffModels } from "./diffModels";
import { loadMonaco } from "./documents";
import type { EditorSession } from "./EditorSession";
import { RenamePrompt, type RenameRequest } from "../lsp/components";
import styles from "./editor.module.css";

function options(): editor.IEditorOptions {
  return {
    fontFamily:
      getSetting("editor.fontFamily") ||
      getComputedStyle(document.documentElement)
        .getPropertyValue("--vc-font-mono")
        .trim(),
    fontSize: getSetting("editor.fontSize"),
    lineHeight: getSetting("editor.lineHeight"),
    fontLigatures: false,
    automaticLayout: true,
    scrollBeyondLastLine: false,
    renderLineHighlight: "line",
    smoothScrolling: false,
    cursorBlinking: "solid",
    padding: { top: 8 },
    bracketPairColorization: { enabled: false },
    stickyScroll: { enabled: false },
    minimap: { enabled: getSetting("editor.minimap") },
    wordWrap: getSetting("editor.wordWrap"),
    renderWhitespace: getSetting("editor.renderWhitespace"),
  };
}

export function MonacoPane({
  session,
  group,
  path,
  model,
  original,
  editableDiff = false,
  targetLine,
}: {
  session: EditorSession;
  group: string;
  path: string;
  model: editor.ITextModel;
  original?: editor.ITextModel;
  editableDiff?: boolean;
  targetLine?: number;
}) {
  const node = useRef<HTMLDivElement>(null);
  const [rename, setRename] = useState<RenameRequest>();

  useLayoutEffect(() => {
    let cancelled = false;
    let dispose: (() => void) | undefined;
    const detach = () => {
      const cleanup = dispose;
      dispose = undefined;
      cleanup?.();
    };
    void loadMonaco()
      .then((monaco) => {
        if (
          cancelled ||
          !node.current ||
          model.isDisposed() ||
          original?.isDisposed()
        )
          return;
        if (original) {
          const diff = monaco.editor.createDiffEditor(node.current, {
            ...options(),
            readOnly: !editableDiff,
            originalEditable: false,
            renderSideBySide: true,
          });
          const untrack = trackDiffModels(original, model, detach);
          diff.setModel({ original, modified: model });
          const modified = diff.getModifiedEditor();
          if (targetLine) {
            const line = Math.min(targetLine, model.getLineCount());
            modified.setPosition({ lineNumber: line, column: 1 });
            modified.revealLineInCenter(line);
          }
          const originalView = diff.getOriginalEditor();
          const source = describeTab(path).path;
          const report = () => session.reportStatus(group, modified);
          const listeners = [modified, originalView].flatMap((view) => [
            view.onDidFocusEditorWidget(() => {
              setContext("editorFocus", true);
              session.activateGroup(group);
            }),
            view.onDidBlurEditorWidget(() => setContext("editorFocus", false)),
          ]);
          const release = editableDiff
            ? session.bindView(group, path, modified)
            : undefined;
          if (editableDiff) {
            listeners.push(
              modified.onDidFocusEditorWidget(report),
              modified.onDidBlurEditorWidget(() => session.focusLost(source)),
              modified.onDidChangeCursorSelection(report),
              model.onDidChangeOptions(report),
            );
            report();
          }
          const stop = settingsStore.subscribe(() =>
            diff.updateOptions(options()),
          );
          dispose = () => {
            untrack();
            stop();
            if (modified.hasWidgetFocus() || originalView.hasWidgetFocus())
              setContext("editorFocus", false);
            listeners.forEach((listener) => listener.dispose());
            release?.();
            diff.setModel(null);
            diff.dispose();
          };
          return;
        }
        const view = monaco.editor.create(node.current, {
          ...options(),
          model,
          ariaLabel: `Text editor: ${path}`,
        });
        const bound = session.bindView(group, path, view);
        const report = () => session.reportStatus(group, view);
        const listeners = [
          ...(session.indexAvailable
            ? [
                view.addAction({
                  id: "intelligence.showDependencies",
                  label: "Show File Dependencies",
                  contextMenuGroupId: "navigation",
                  run: () => {
                    void runCommand("intelligence.showDependencies");
                  },
                }),
              ]
            : []),
          view.onDidFocusEditorWidget(() => {
            setContext("editorFocus", true);
            session.activateGroup(group);
            report();
          }),
          view.onDidBlurEditorWidget(() => {
            setContext("editorFocus", false);
            session.focusLost(path);
          }),
          view.onDidChangeCursorSelection(() => {
            report();
            session.languageClient?.updateOutline(model);
          }),
          model.onDidChangeOptions(report),
        ];
        const surface = node.current;
        const keyboard = (event: KeyboardEvent) => {
          if (
            (event.key !== "F2" && event.key !== "F12") ||
            event.ctrlKey ||
            event.shiftKey ||
            event.altKey ||
            event.metaKey
          )
            return;
          const client = session.languageClient,
            cursor = view.getPosition();
          if (!client?.supports(model) || !cursor) return;
          event.preventDefault();
          event.stopPropagation();
          if (event.key === "F2") setRename({ client, model, cursor });
          else void client.goToDefinition(model, cursor).catch(showError);
        };
        const definitionClick = (event: MouseEvent) => {
          if (
            event.button !== 0 ||
            (!event.ctrlKey && !event.metaKey) ||
            event.shiftKey ||
            event.altKey
          )
            return;
          const client = session.languageClient;
          const cursor = view.getTargetAtClientPoint(
            event.clientX,
            event.clientY,
          )?.position;
          if (!client?.supports(model) || !cursor) return;
          event.preventDefault();
          event.stopPropagation();
          void client.goToDefinition(model, cursor).catch(showError);
        };
        surface.addEventListener("keydown", keyboard, true);
        surface.addEventListener("mousedown", definitionClick, true);
        const stop = settingsStore.subscribe(() =>
          view.updateOptions(options()),
        );
        if (view.hasWidgetFocus()) setContext("editorFocus", true);
        report();
        session.languageClient?.updateOutline(model);
        dispose = () => {
          surface.removeEventListener("keydown", keyboard, true);
          surface.removeEventListener("mousedown", definitionClick, true);
          stop();
          listeners.forEach((listener) => listener.dispose());
          if (view.hasWidgetFocus()) setContext("editorFocus", false);
          bound();
          view.dispose();
        };
      })
      .catch(showError);
    return () => {
      cancelled = true;
      detach();
    };
  }, [session, group, path, model, original, editableDiff, targetLine]);

  return (
    <>
      <div className={styles.surface} data-editor-path={path} ref={node} />
      {rename && (
        <RenamePrompt request={rename} close={() => setRename(undefined)} />
      )}
    </>
  );
}
