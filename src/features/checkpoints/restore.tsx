import { useEffect, useState } from "react";
import { ModalFrame } from "../../design/primitives/Dialog";
import { Button } from "../../design/primitives/controls";
import { HostError } from "../../host/connection";
import type { CheckpointChange } from "../../protocol/generated/CheckpointChange";
import type { EditorSession } from "../editor/EditorSession";
import { editorStore } from "../editor/documents";
import { gitPath } from "../git/status";
import { showToast } from "../../shell/toasts";
import { useAction } from "../../shell/useAction";
import styles from "./checkpoints.module.css";

export function RestoreCheckpoint({
  session,
  id,
  close,
}: {
  session: EditorSession;
  id: string;
  close(): void;
}) {
  const [files, setFiles] = useState<CheckpointChange[]>();
  const [selected, setSelected] = useState<Set<string>>(new Set());
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const documents = editorStore((state) => state.documents);
  const dirty = [...documents.values()].flatMap((doc) =>
    doc.loadState === "ready" && doc.dirty ? [doc.path] : [],
  );
  const changes = files?.filter((file) => selected.has(file.path)) ?? [];
  const conflicts = (files ?? []).filter(({ path }) =>
    dirty.includes(gitPath(session.workspace.rootPath, path)),
  );
  const selectedConflicts = conflicts.filter(({ path }) => selected.has(path));
  useEffect(() => {
    let active = true;
    void session.connection
      .call("checkpoints.diff", { id, against: "working" })
      .then(({ files }) => {
        if (active) {
          setFiles(files);
          setSelected(new Set(files.map(({ path }) => path)));
        }
      })
      .catch((err: unknown) => {
        if (active) setError(HostError.from(err).message);
      });
    return () => {
      active = false;
    };
  }, [session, id]);
  async function restore(paths?: string[]) {
    if (busy) return;
    setBusy(true);
    setError("");
    try {
      const result = await session.connection.call("checkpoints.restore", {
        id,
        paths,
        dirtyPaths: dirty,
        confirm: true,
      });
      showToast(
        `Restored ${result.restored} · moved to Trash ${result.removed}${result.notRemoved.length ? ` · not removed: ${result.notRemoved.join(", ")}` : ""}`,
      );
      close();
    } catch (err) {
      setError(HostError.from(err).message);
    } finally {
      setBusy(false);
    }
  }
  const all = useAction(
    "checkpoints.restoreAll",
    "Restore All",
    "Checkpoints",
    () => restore(),
    !files?.length || busy || !!conflicts.length,
  );
  const some = useAction(
    "checkpoints.restoreSelected",
    "Restore Selected",
    "Checkpoints",
    () => restore([...selected]),
    !changes.length || busy || !!selectedConflicts.length,
  );
  return (
    <ModalFrame label="Restore Checkpoint" cancel={close}>
      <div className={styles.dialog}>
        <h2>Restore Checkpoint</h2>
        <p>
          A safety checkpoint is created before any file changes. Files added
          since this checkpoint are moved to Trash.
        </p>
        {files && (
          <p>
            {files.length} changed files ·{" "}
            {files.filter(({ status }) => status === "A").length} to remove
          </p>
        )}
        {conflicts.length > 0 && (
          <p role="alert">
            Save or close unsaved buffers first:{" "}
            {conflicts.map(({ path }) => path).join(", ")}
          </p>
        )}
        {error && <p role="alert">{error}</p>}
        {files?.length === 0 && (
          <p>The working tree matches this checkpoint.</p>
        )}
        <ul className={styles.files}>
          {files?.map(({ path, status }) => (
            <li key={path}>
              <label>
                <input
                  type="checkbox"
                  checked={selected.has(path)}
                  onChange={(event) => {
                    const toggle = event.target.checked;
                    setSelected((prior) => {
                      const next = new Set(prior);
                      if (toggle) next.add(path);
                      else next.delete(path);
                      return next;
                    });
                  }}
                />
                {path}{" "}
                <small>· {status === "A" ? "Move to Trash" : "Restore"}</small>
              </label>
            </li>
          ))}
        </ul>
        <div className={styles.actions}>
          <Button onClick={close}>Cancel</Button>
          <Button
            onClick={some}
            disabled={!changes.length || busy || !!selectedConflicts.length}
          >
            Restore Selected
          </Button>
          <Button
            variant="primary"
            onClick={all}
            disabled={!files?.length || busy || !!conflicts.length}
          >
            Restore All
          </Button>
        </div>
      </div>
    </ModalFrame>
  );
}
