import { disposeTextModel } from "../editor/diffModels";
import { useEffect, useState } from "react";
import type { editor } from "monaco-editor";
import { HostError } from "../../host/connection";
import type { GitDiffFile } from "../../protocol/generated/GitDiffFile";
import { languageForPath } from "../editor/EditorDocuments";
import type { EditorSession } from "../editor/EditorSession";
import { loadMonaco } from "../editor/documents";
import type { ReadyDocument } from "../editor/documents";
import { MonacoPane } from "../editor/MonacoPane";
import { useText } from "../voice/strings";
import { gitStore } from "./GitSession";
import { relativeGitPath } from "./status";
import styles from "./git.module.css";

export function GitDiffPane({
  session,
  group,
  tabKey,
  path,
  staged,
  ready,
}: {
  session: EditorSession;
  group: string;
  tabKey: string;
  path: string;
  staged: boolean;
  ready?: ReadyDocument;
}) {
  const root =
    gitStore((state) => state.info?.topLevel) ?? session.workspace.rootPath;
  const revision = gitStore((state) => state.revision);
  const [diff, setDiff] = useState<GitDiffFile>();
  const [error, setError] = useState<string>();
  const [models, setModels] = useState<{
    original: editor.ITextModel;
    modified: editor.ITextModel;
  }>();
  const binary = useText("editor.binary");

  useEffect(() => {
    let alive = true;
    const relative = relativeGitPath(root, path);
    if (relative) {
      void session.connection
        .call("git.diffFile", { root, path: relative, staged })
        .then(
          (next) => {
            if (alive) {
              setError(undefined);
              setDiff(next);
            }
          },
          (error: unknown) => {
            if (alive) setError(HostError.from(error).message);
          },
        );
    }
    return () => {
      alive = false;
    };
  }, [root, path, staged, session, revision]);

  const original = diff?.original ?? "";
  const modified = staged ? (diff?.modified ?? "") : "";
  const displayText = !!diff && !diff.binary;
  useEffect(() => {
    if (!displayText) return;
    let alive = true;
    let owned: typeof models;
    void loadMonaco()
      .then((monaco) => {
        if (!alive) return;
        const language = languageForPath(monaco, path)?.id;
        owned = {
          original: monaco.editor.createModel(original, language),
          modified: monaco.editor.createModel(modified, language),
        };
        setModels(owned);
      })
      .catch((cause: unknown) => {
        if (alive) setError(HostError.from(cause).message);
      });
    return () => {
      alive = false;
      disposeTextModel(owned?.original);
      disposeTextModel(owned?.modified);
    };
  }, [displayText, original, modified, path]);

  if (error || diff?.binary)
    return <p className={styles.diffMessage}>{error ?? binary}</p>;
  if (!models || models.original.isDisposed() || !diff) return null;
  const live = !staged ? ready?.model : undefined;
  if (!staged && diff.modified !== null && !live) return null;
  return (
    <MonacoPane
      session={session}
      group={group}
      path={tabKey}
      model={live ?? models.modified}
      original={models.original}
      editableDiff={!!live}
    />
  );
}
