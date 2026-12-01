import { useCallback, useEffect, useState } from "react";
import { Button, TextInput } from "../../design/primitives/controls";
import { confirm, ModalFrame } from "../../design/primitives/Dialog";
import type { Checkpoint } from "../../protocol/generated/Checkpoint";
import type { EditorSession } from "../editor/EditorSession";
import { registerCommand, runCommand } from "../../shell/commands";
import { showError, showToast } from "../../shell/toasts";
import { useAction } from "../../shell/useAction";
import { RestoreCheckpoint } from "./restore";
import styles from "./checkpoints.module.css";

export function checkpointTitle(
  checkpoint: Checkpoint,
  names: Record<string, string> = {},
) {
  if (checkpoint.name) return checkpoint.name;
  switch (checkpoint.reason) {
    case "manual":
      return "Manual";
    case "before_restore":
      return "Before restore";
    case "before_merge":
      return "Before merge";
    case "before_agent_turn": {
      const title = checkpoint.sessionId && names[checkpoint.sessionId];
      return title ? `Before agent turn · ${title}` : "Before agent turn";
    }
  }
}

function relativeTime(value: string) {
  const time = new Date(value);
  const minutes = Math.floor((Date.now() - time.getTime()) / 60000);
  if (minutes < 1) return "Just now";
  if (minutes < 60) return `${minutes}m ago`;
  if (minutes < 1440) return `${Math.floor(minutes / 60)}h ago`;
  return time.toLocaleDateString();
}

export async function showCheckpoint(id?: string) {
  await runCommand("view.showSourceControl");
  requestAnimationFrame(() => {
    const line = id
      ? document.getElementById(`checkpoint:${id}`)
      : document.getElementById("checkpoint-heading");
    line?.scrollIntoView({ block: "nearest" });
    line?.focus({ preventScroll: true });
  });
}

export function CheckpointsList({ session }: { session: EditorSession }) {
  const { connection: host, workspace } = session;
  const [items, setItems] = useState<Checkpoint[]>([]);
  const [names, setNames] = useState<Record<string, string>>({});
  const [nameDialog, setNameDialog] = useState<Checkpoint | "new">();
  const [restore, setRestore] = useState<string>();
  const refresh = useCallback(async () => {
    const [checkpoints, agents] = await Promise.all([
      host.call("checkpoints.list", { workspaceId: workspace.id }),
      host.call("agents.listSessions", { workspaceId: workspace.id }),
    ]);
    setItems(checkpoints);
    setNames(
      Object.fromEntries(agents.sessions.map(({ id, title }) => [id, title])),
    );
  }, [host, workspace.id]);
  useEffect(() => {
    const stops = [
      host.on("checkpoints.changed", ({ workspaceId }) => {
        if (workspaceId === workspace.id) void refresh().catch(showError);
      }),
      host.on("host.eventsLost", () => void refresh().catch(showError)),
    ];
    void refresh().catch(showError);
    return () => stops.forEach((stop) => stop());
  }, [host, refresh, workspace.id]);
  useEffect(() => {
    const stops = [
      registerCommand({
        id: "checkpoints.create",
        category: "Checkpoints",
        title: "Create Checkpoint…",
        run: () => {
          setNameDialog("new");
        },
      }),
      registerCommand({
        id: "checkpoints.show",
        category: "Checkpoints",
        title: "Show Checkpoints",
        run: () => showCheckpoint(),
      }),
    ];
    return () => stops.forEach((stop) => stop());
  }, []);
  return (
    <section className={styles.list} aria-labelledby="checkpoint-heading">
      <header>
        <h2 id="checkpoint-heading" tabIndex={-1}>
          Checkpoints
        </h2>
        <Button size="sm" onClick={() => void runCommand("checkpoints.create")}>
          Create Checkpoint…
        </Button>
      </header>
      {items.map((item) => (
        <Row
          key={item.id}
          item={item}
          label={checkpointTitle(item, names)}
          session={session}
          rename={() => setNameDialog(item)}
          restore={() => setRestore(item.id)}
        />
      ))}
      {nameDialog && (
        <NameDialog
          session={session}
          item={nameDialog === "new" ? undefined : nameDialog}
          close={() => setNameDialog(undefined)}
        />
      )}
      {restore && (
        <RestoreCheckpoint
          session={session}
          id={restore}
          close={() => setRestore(undefined)}
        />
      )}
    </section>
  );
}
function Row({
  item,
  label,
  session,
  rename,
  restore,
}: {
  item: Checkpoint;
  label: string;
  session: EditorSession;
  rename(): void;
  restore(): void;
}) {
  const id = item.id,
    host = session.connection;
  const compare = useAction(
    `checkpoints.compare:${id}`,
    "Compare with Working Tree",
    "Checkpoints",
    () => session.openCheckpoint(id),
  );
  const pin = useAction(
    `checkpoints.pin:${id}`,
    item.pinned ? "Unpin" : "Pin",
    "Checkpoints",
    async () => {
      await host.call("checkpoints.pin", { id, pinned: !item.pinned });
    },
  );
  const change = useAction(
    `checkpoints.rename:${id}`,
    "Rename Checkpoint",
    "Checkpoints",
    rename,
  );
  const revert = useAction(
    `checkpoints.restore:${id}`,
    "Restore Checkpoint",
    "Checkpoints",
    restore,
  );
  const remove = useAction(
    `checkpoints.delete:${id}`,
    "Delete Checkpoint",
    "Checkpoints",
    async () => {
      if (
        (await confirm({
          title: "Delete Checkpoint?",
          body: label,
          cancelId: "cancel",
          actions: [
            { id: "delete", label: "Delete Checkpoint" },
            { id: "cancel", label: "Cancel" },
          ],
        })) === "delete"
      ) {
        await host.call("checkpoints.delete", { id });
      }
    },
    item.pinned,
  );
  return (
    <article id={`checkpoint:${id}`} tabIndex={-1} className={styles.row}>
      <strong>{label}</strong>
      <small>
        {relativeTime(item.createdAt)} · {item.files} files
      </small>
      <div className={styles.actions}>
        <Button size="sm" onClick={compare}>
          Compare with Working Tree
        </Button>
        <Button size="sm" onClick={revert}>
          Restore…
        </Button>
        <Button size="sm" onClick={pin}>
          {item.pinned ? "Unpin" : "Pin"}
        </Button>
        <Button size="sm" onClick={change}>
          Rename
        </Button>
        <Button size="sm" disabled={item.pinned} onClick={remove}>
          Delete
        </Button>
      </div>
    </article>
  );
}
function NameDialog({
  session,
  item,
  close,
}: {
  session: EditorSession;
  item?: Checkpoint;
  close(): void;
}) {
  const [name, setName] = useState(item?.name ?? "");
  const [busy, setBusy] = useState(false);
  const label = item ? "Rename Checkpoint" : "Create Checkpoint";
  const save = useAction(
    "checkpoints.saveName",
    label,
    "Checkpoints",
    async () => {
      if (busy) return;
      setBusy(true);
      try {
        if (item)
          await session.connection.call("checkpoints.rename", {
            id: item.id,
            name: name.trim() || null,
          });
        else
          await session.connection.call("checkpoints.create", {
            workspaceId: session.workspace.id,
            name: name.trim() || undefined,
            reason: "manual",
          });
        showToast(item ? "Checkpoint renamed" : "Checkpoint created");
        close();
      } finally {
        setBusy(false);
      }
    },
    busy,
  );
  return (
    <ModalFrame label={label} cancel={close}>
      <form
        className={styles.dialog}
        onSubmit={(event) => {
          event.preventDefault();
          save();
        }}
      >
        <h2>{label}</h2>
        <TextInput
          aria-label="Checkpoint name"
          placeholder="Optional name"
          value={name}
          onChange={(event) => setName(event.target.value)}
        />
        <div className={styles.actions}>
          <Button onClick={close}>Cancel</Button>
          <Button type="submit" disabled={busy} variant="primary">
            {label}
          </Button>
        </div>
      </form>
    </ModalFrame>
  );
}
