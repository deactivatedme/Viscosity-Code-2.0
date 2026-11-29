import { disposeTextModel } from "../editor/diffModels";
import { useEffect, useState } from "react";
import type { editor } from "monaco-editor";
import { Button } from "../../design/primitives/controls";
import { HostError } from "../../host/connection";
import type { CheckpointChange } from "../../protocol/generated/CheckpointChange";
import { useAction } from "../../shell/useAction";
import type { EditorSession } from "../editor/EditorSession";
import { loadMonaco } from "../editor/documents";
import { languageForPath } from "../editor/EditorDocuments";
import { MonacoPane } from "../editor/MonacoPane";
import { gitPath } from "../git/status";
import styles from "./checkpoints.module.css";

export function CheckpointDiffPane({
  session,
  group,
  id,
  tab,
}: {
  session: EditorSession;
  group: string;
  id: string;
  tab: string;
}) {
  const [files, setFiles] = useState<CheckpointChange[]>();
  const [selected, setSelected] = useState<CheckpointChange>();
  const [error, setError] = useState("");
  useEffect(() => {
    let live = true;
    void session.connection
      .call("checkpoints.diff", { id, against: "working" })
      .then(({ files }) => {
        if (live) setFiles(files);
      })
      .catch((error: unknown) => {
        if (live) setError(HostError.from(error).message);
      });
    return () => {
      live = false;
    };
  }, [id, session]);
  return (
    <section className={styles.diff} aria-label="Checkpoint changes">
      <div>
        <h2>Checkpoint ↔ Working Tree</h2>
        {error && <p role="alert">{error}</p>}
        {files?.length === 0 && <p>No file changes</p>}
        {files?.map((file) => (
          <ChangedFile
            key={file.path}
            file={file}
            id={id}
            active={selected?.path === file.path}
            select={() => setSelected(file)}
          />
        ))}
      </div>
      {selected && (
        <FileDiff
          key={selected.path}
          session={session}
          group={group}
          id={id}
          tab={tab}
          file={selected}
        />
      )}
    </section>
  );
}
function ChangedFile({
  file,
  id,
  active,
  select,
}: {
  file: CheckpointChange;
  id: string;
  active: boolean;
  select(): void;
}) {
  const open = useAction(
    `checkpoints.openDiff:${id}:${file.path}`,
    "View Checkpoint File",
    "Checkpoints",
    select,
  );
  return (
    <Button aria-pressed={active} onClick={open}>
      {file.status} · {file.path}{" "}
      {file.binary
        ? "(binary)"
        : `+${file.additions ?? 0} −${file.deletions ?? 0}`}
    </Button>
  );
}
function FileDiff({
  session,
  group,
  id,
  tab,
  file,
}: {
  session: EditorSession;
  group: string;
  id: string;
  tab: string;
  file: CheckpointChange;
}) {
  const [error, setError] = useState("");
  const [models, setModels] = useState<{
    original: editor.ITextModel;
    modified: editor.ITextModel;
  }>();
  useEffect(() => {
    let live = true;
    let owned: typeof models;
    const host = session.connection;
    const path = gitPath(session.workspace.rootPath, file.path);
    void Promise.all([
      host.call("checkpoints.fileContent", { id, path: file.path }),
      file.status === "D"
        ? Promise.resolve({ content: "" })
        : host.call("fs.readFile", { path }),
      loadMonaco(),
    ])
      .then(([left, right, monaco]) => {
        if (!live) return;
        if (left.binary) {
          setError("Binary file");
          return;
        }
        const language = languageForPath(monaco, path)?.id;
        owned = {
          original: monaco.editor.createModel(left.content ?? "", language),
          modified: monaco.editor.createModel(right.content, language),
        };
        setModels(owned);
      })
      .catch((error: unknown) => {
        if (live) setError(HostError.from(error).message);
      });
    return () => {
      live = false;
      disposeTextModel(owned?.original);
      disposeTextModel(owned?.modified);
    };
  }, [id, file, session]);
  return error ? (
    <p role="alert">{error}</p>
  ) : models && !models.modified.isDisposed() ? (
    <MonacoPane
      session={session}
      group={group}
      path={tab}
      model={models.modified}
      original={models.original}
    />
  ) : null;
}
