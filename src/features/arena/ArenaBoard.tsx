import { Select } from "../../design/primitives/settingsControls";
import { useEffect, useState } from "react";
import { Button } from "../../design/primitives/controls";
import { confirm, ModalFrame } from "../../design/primitives/Dialog";
import type { ArenaDetails } from "../../protocol/generated/ArenaDetails";
import type { ArenaContestant } from "../../protocol/generated/ArenaContestant";
import type { GitChangedFile } from "../../protocol/generated/GitChangedFile";
import { HostError } from "../../host/connection";
import { showError, showToast } from "../../shell/toasts";
import { useAction } from "../../shell/useAction";
import type { EditorSession } from "../editor/EditorSession";
import type { AgentUI } from "../agents/AgentUI";
import { agentStore } from "../agents/AgentUI";
import { gitStore } from "../git/GitSession";
import styles from "./arena.module.css";

function time(number: number | null) {
  return number === null ? "Unavailable" : `${(number / 1000).toFixed(1)} s`;
}
const validationPassed = (item: ArenaContestant) =>
  item.validation?.exitCode === 0 && !item.validation.timedOut;
export function ArenaBoard({
  editor,
  agents,
  id,
}: {
  editor: EditorSession;
  agents?: AgentUI;
  id: string;
}) {
  const host = editor.connection,
    root = editor.workspace.rootPath;
  const [details, setDetails] = useState<ArenaDetails>();
  const [files, setFiles] = useState<Record<number, GitChangedFile[]>>({});
  const [error, setError] = useState("");
  const [elapsed, setElapsed] = useState(0);
  const [pairPath, setPairPath] = useState("");
  const [pick, setPick] = useState<ArenaContestant>();
  const branch = gitStore((state) => state.info?.branch ?? undefined);
  useEffect(() => {
    let live = true;
    const refresh = async () => {
      const next = await host.call("arena.get", { arenaId: id });
      if (live) setDetails(next);
    };
    void refresh().catch((error: unknown) => {
      if (live) setError(HostError.from(error).message);
    });
    const stop = host.on("arena.changed", ({ arenaId }) => {
      if (arenaId === id) void refresh().catch(showError);
    });
    return () => {
      live = false;
      stop();
    };
  }, [id, host]);
  useEffect(() => {
    if (!details) return;
    let live = true;
    const arena = details.arena;
    void Promise.all(
      details.contestants.map(
        async (item) =>
          [
            item.idx,
            item.commitSha && item.worktreePath
              ? (
                  await host.call("git.diffRefs", {
                    root,
                    base: arena.baseSha,
                    head: item.commitSha,
                  })
                ).files
              : [],
          ] as const,
      ),
    )
      .then((rows) => {
        if (live) setFiles(Object.fromEntries(rows));
      })
      .catch(showError);
    return () => {
      live = false;
    };
  }, [host, root, details]);
  const arena = details?.arena;
  const running = arena?.status === "running";
  const started = arena?.createdAt;
  useEffect(() => {
    if (!running || !started) return;
    const update = () =>
      setElapsed(Math.max(0, Date.now() - Date.parse(started)));
    update();
    const timer = setInterval(update, 500);
    return () => clearInterval(timer);
  }, [running, started]);
  const picked = details?.contestants.find(
    (item) => item.idx === arena?.pickedContestant,
  );
  const cancel = useAction(
    `arena.cancel:${id}`,
    "Cancel Arena",
    "Arena",
    async () => {
      await host.call("arena.cancel", { arenaId: id });
    },
    !running,
  );
  const merge = useAction(
    `arena.merge:${id}`,
    "Merge Picked Result",
    "Arena",
    async () => {
      if (!picked || !branch) return;
      if (
        (await confirm({
          title: `Merge the picked result into ${branch}?`,
          body: `This creates a merge commit on ${branch}, the branch checked out in this workspace.`,
          actions: [
            { id: "merge", label: "Merge", variant: "primary" },
            { id: "cancel", label: "Cancel" },
          ],
          cancelId: "cancel",
        })) !== "merge"
      )
        return;
      await host.call("arena.merge", {
        arenaId: id,
        contestant: picked.idx,
        confirm: true,
      });
      showToast(`Merged picked result into ${branch}.`);
    },
    running || !picked?.worktreePath || !branch,
  );
  const cleanup = useAction(
    `arena.cleanup:${id}`,
    "Clean Up Worktrees",
    "Arena",
    async () => {
      if (
        (await confirm({
          title: "Clean up worktrees?",
          body: "Remove all Arena worktrees and their branches, including any unmerged work.",
          actions: [
            { id: "clean", label: "Clean Up Worktrees" },
            { id: "cancel", label: "Cancel" },
          ],
          cancelId: "cancel",
        })) !== "clean"
      )
        return;
      await host.call("arena.cleanup", { arenaId: id, confirm: true });
      showToast("Arena worktrees removed.");
    },
    running,
  );
  if (!details || !arena)
    return (
      <section className={styles.view}>
        <h2>Arena</h2>
        {error && <p role="alert">{error}</p>}
      </section>
    );
  const pairing = new Map<string, ArenaContestant[]>();
  for (const item of details.contestants) {
    for (const file of files[item.idx] ?? [])
      pairing.set(file.path, [...(pairing.get(file.path) ?? []), item]);
  }
  const available = [...pairing].filter(([, items]) => items.length >= 2);
  return (
    <section className={styles.view} aria-label="Arena results">
      <header className={styles.actions}>
        <h2>Arena</h2>
        <span>
          {running
            ? "Running"
            : arena.status === "cancelled"
              ? "Cancelled"
              : "Completed"}
        </span>
        {running && (
          <Button size="sm" onClick={cancel}>
            Cancel Arena
          </Button>
        )}
        {!running && arena.validation && (
          <span>
            {details.contestants.filter(validationPassed).length} of{" "}
            {details.contestants.length} passed validation
          </span>
        )}
      </header>
      <p>{arena.prompt}</p>
      <div
        className={styles.columns}
        style={{
          gridTemplateColumns: `repeat(${details.contestants.length}, minmax(14rem, 1fr))`,
        }}
      >
        {details.contestants.map((item) => (
          <Contestant
            key={item.idx}
            id={id}
            item={item}
            result={files[item.idx] ?? []}
            picked={arena.pickedContestant === item.idx}
            editor={editor}
            agents={agents}
            base={arena.baseSha}
            elapsed={elapsed}
            choose={() => setPick(item)}
            finished={!running}
          />
        ))}
      </div>
      {available.length > 0 && (
        <section className={styles.compare}>
          <h3>Compare contestant versions</h3>
          <div className={styles.field}>
            <span>File changed by multiple contestants</span>
            <Select
              label="File changed by multiple contestants"
              value={pairPath}
              placeholder="Choose a file"
              options={available.map(([path]) => path)}
              onChange={setPairPath}
            />
          </div>
          {pairPath &&
            (pairing.get(pairPath) ?? []).flatMap((first, index, list) =>
              list
                .slice(index + 1)
                .map((second) => (
                  <Pair
                    key={`${first.idx}:${second.idx}`}
                    path={pairPath}
                    first={first}
                    second={second}
                    editor={editor}
                    id={id}
                  />
                )),
            )}
        </section>
      )}
      {!running && (
        <div className={styles.actions}>
          {picked && (
            <Button
              variant="primary"
              onClick={merge}
              disabled={!picked.worktreePath || !branch}
            >
              Merge Picked Result into {branch ?? "current branch"}
            </Button>
          )}
          {details.contestants.some(({ worktreePath }) => worktreePath) && (
            <Button onClick={cleanup}>Clean Up Worktrees</Button>
          )}
        </div>
      )}
      {pick && (
        <PickDialog
          item={pick}
          id={id}
          editor={editor}
          close={() => setPick(undefined)}
        />
      )}
    </section>
  );
}

function Contestant({
  id,
  item,
  result,
  picked,
  editor,
  agents,
  base,
  elapsed,
  choose,
  finished,
}: {
  id: string;
  item: ArenaContestant;
  result: GitChangedFile[];
  picked: boolean;
  editor: EditorSession;
  agents?: AgentUI;
  base: string;
  elapsed: number;
  choose(): void;
  finished: boolean;
}) {
  const session = agentStore((state) =>
    state.sessions.find(({ id }) => id === item.sessionId),
  );
  const focus = useAction(
    `arena.conversation:${id}:${item.idx}`,
    "Open Conversation",
    "Arena",
    async () => {
      await agents?.select(item.sessionId);
    },
    !agents,
  );
  const chooseResult = useAction(
    `arena.choose:${id}:${item.idx}`,
    "Pick This Result",
    "Arena",
    choose,
    !finished || !item.commitSha,
  );
  const status =
    session?.status === "awaitingPermission" && item.status === "running"
      ? "Awaiting permission"
      : ({
          running: "Running",
          completed: "Completed",
          failed: "Failed",
          cancelled: "Cancelled",
          no_changes: "No changes",
        }[item.status] ?? item.status);
  const usage = item.usage?.type === "usage" ? item.usage : undefined;
  return (
    <article
      className={styles.contestant}
      aria-label={`Contestant ${item.idx + 1}`}
    >
      <header>
        <h3>{item.adapterName}</h3>
        <small>{item.model ?? "Default model"}</small>
      </header>
      <p>
        {status} · {time(item.status === "running" ? elapsed : item.durationMs)}
        {picked && " · Picked by you"}
      </p>
      {item.error && <p role="alert">{item.error}</p>}
      <h4>Changes</h4>
      <p>
        {item.filesChanged === null
          ? "Files unavailable"
          : `${item.filesChanged} files`}{" "}
        · +{item.additions ?? "Unavailable"} −{item.deletions ?? "Unavailable"}
      </p>
      {result.map((file) => (
        <ViewDiff
          key={file.path}
          id={`${id}:${item.idx}`}
          base={base}
          head={item.commitSha ?? ""}
          file={file}
          editor={editor}
        />
      ))}
      <h4>Validation</h4>
      {item.validation ? (
        <details>
          <summary>
            {item.validation.timedOut
              ? "Timed out"
              : item.validation.exitCode === null
                ? "Exit code unavailable"
                : `Exit ${item.validation.exitCode}`}
          </summary>
          <pre>
            {item.validation.command.join(" ")}
            {"\n"}
            {item.validation.outputTail}
          </pre>
        </details>
      ) : (
        <p>Unavailable</p>
      )}
      <h4>Usage</h4>
      {usage ? (
        <p>
          Input {usage.inputTokens ?? "Unavailable"} · Output{" "}
          {usage.outputTokens ?? "Unavailable"} · Cost{" "}
          {usage.costUsd === null ? "Unavailable" : `$${usage.costUsd}`} ·{" "}
          {usage.provenance}
        </p>
      ) : (
        <p>Unavailable</p>
      )}
      <div className={styles.actions}>
        <Button size="sm" onClick={focus} disabled={!agents}>
          Open Conversation
        </Button>
        <Button
          size="sm"
          onClick={chooseResult}
          disabled={!finished || !item.commitSha}
        >
          Pick This Result
        </Button>
      </div>
    </article>
  );
}

function ViewDiff({
  id,
  base,
  head,
  file,
  editor,
}: {
  id: string;
  base: string;
  head: string;
  file: GitChangedFile;
  editor: EditorSession;
}) {
  const open = useAction(
    `arena.diff:${id}:${file.path}`,
    "View Diff",
    "Arena",
    () =>
      editor.openRefDiff({
        root: editor.workspace.rootPath,
        path: file.path,
        original: file.origPath ?? file.path,
        base,
        head,
      }),
  );
  return (
    <Button size="sm" onClick={open} title={file.path}>
      View Diff · {file.path} +{file.additions ?? "Unavailable"} −
      {file.deletions ?? "Unavailable"}
    </Button>
  );
}
function Pair({
  id,
  path,
  first,
  second,
  editor,
}: {
  id: string;
  path: string;
  first: ArenaContestant;
  second: ArenaContestant;
  editor: EditorSession;
}) {
  const open = useAction(
    `arena.pair:${id}:${first.idx}:${second.idx}`,
    "Compare Contestant Versions",
    "Arena",
    () => {
      if (first.commitSha && second.commitSha)
        editor.openRefDiff({
          root: editor.workspace.rootPath,
          path,
          original: path,
          base: first.commitSha,
          head: second.commitSha,
        });
    },
  );
  return (
    <Button size="sm" onClick={open}>
      Compare {first.adapterName} {first.idx + 1} ↔ {second.adapterName}{" "}
      {second.idx + 1}
    </Button>
  );
}
function PickDialog({
  id,
  item,
  editor,
  close,
}: {
  id: string;
  item: ArenaContestant;
  editor: EditorSession;
  close(): void;
}) {
  const [note, setNote] = useState("");
  const save = useAction(
    `arena.pick:${id}`,
    "Pick This Result",
    "Arena",
    async () => {
      await editor.connection.call("arena.pick", {
        arenaId: id,
        contestant: item.idx,
        note: note.trim() || undefined,
      });
      close();
    },
  );
  return (
    <ModalFrame label="Pick Arena Result" cancel={close}>
      <form
        className={styles.form}
        onSubmit={(event) => {
          event.preventDefault();
          save();
        }}
      >
        <h2>Pick Arena Result</h2>
        <p>Record your choice of {item.adapterName}.</p>
        <label>
          Optional note
          <textarea
            value={note}
            onChange={(event) => setNote(event.target.value)}
          />
        </label>
        <div className={styles.actions}>
          <Button onClick={close}>Cancel</Button>
          <Button type="submit" variant="primary">
            Record Pick
          </Button>
        </div>
      </form>
    </ModalFrame>
  );
}
