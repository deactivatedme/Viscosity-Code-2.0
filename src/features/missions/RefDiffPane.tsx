import { disposeTextModel } from "../editor/diffModels";
import { useEffect, useState } from "react";
import type { editor } from "monaco-editor";
import { HostError } from "../../host/connection";
import { loadMonaco } from "../editor/documents";
import { languageForPath } from "../editor/EditorDocuments";
import type { EditorSession } from "../editor/EditorSession";
import { MonacoPane } from "../editor/MonacoPane";
import { readRefDiff } from "../editor/tabs";
import { gitPath } from "../git/status";
import styles from "./missions.module.css";

/** The file as it is on disk: an empty head means the working tree, not a commit. */
async function workingTree(session: EditorSession, path: string) {
  try {
    const file = await session.connection.call("fs.readFile", { path });
    return { content: file.content, binary: false };
  } catch (error) {
    const code = HostError.from(error).code;
    if (code === "not_found") return { content: "", binary: false };
    if (code === "binary_file") return { content: null, binary: true };
    throw error;
  }
}

export function RefDiffPane({
  session,
  group,
  tab,
}: {
  session: EditorSession;
  group: string;
  tab: string;
}) {
  const [models, setModels] = useState<{
    original: editor.ITextModel;
    modified: editor.ITextModel;
  }>();
  const [error, setError] = useState("");
  const reference = readRefDiff(tab);
  useEffect(() => {
    const ref = readRefDiff(tab);
    if (!ref) return;
    let active = true;
    let owned: typeof models;
    void Promise.all([
      session.connection.call("git.fileAtRef", {
        root: ref.root,
        ref: ref.base,
        path: ref.original,
      }),
      ref.head
        ? session.connection.call("git.fileAtRef", {
            root: ref.root,
            ref: ref.head,
            path: ref.path,
          })
        : workingTree(session, gitPath(ref.root, ref.path)),
      loadMonaco(),
    ])
      .then(([original, modified, monaco]) => {
        if (!active) return;
        if (original.binary || modified.binary) {
          setError("Binary file changes cannot be displayed as text.");
          return;
        }
        const lang = languageForPath(monaco, gitPath(ref.root, ref.path))?.id;
        owned = {
          original: monaco.editor.createModel(original.content ?? "", lang),
          modified: monaco.editor.createModel(modified.content ?? "", lang),
        };
        setModels(owned);
      })
      .catch((error: unknown) => {
        if (active) setError(HostError.from(error).message);
      });
    return () => {
      active = false;
      disposeTextModel(owned?.original);
      disposeTextModel(owned?.modified);
    };
  }, [tab, session]);
  if (error) return <p className={styles.notice}>{error}</p>;
  if (!models || models.original.isDisposed()) return null;
  return (
    <MonacoPane
      session={session}
      group={group}
      path={tab}
      model={models.modified}
      original={models.original}
      targetLine={reference?.line}
    />
  );
}
