import { useEffect, useState } from "react";
import { Button } from "../../design/primitives/controls";
import type { AgentOverviewRow } from "../../protocol/generated/AgentOverviewRow";
import type { MissionDetails } from "../../protocol/generated/MissionDetails";
import { listCommands, runCommand } from "../../shell/commands";
import { showError } from "../../shell/toasts";
import { useAction } from "../../shell/useAction";
import { MissionGraph } from "../missions/MissionGraph";
import { type Context, canOpen, local } from "./actions";
import { dashboardStore } from "./DashboardData";
import {
  agentText,
  duration,
  elapsedText,
  stateText,
  stepName,
  UNAVAILABLE,
  usageText,
} from "./model";
import styles from "./dashboard.module.css";

function run(id: string) {
  void Promise.resolve(runCommand(id)).catch(showError);
}

/** Shown only while its command applies: no control without behaviour. */
function CommandButton({ id, label }: { id: string; label: string }) {
  const command = listCommands().find((item) => item.id === id);
  if (!command || !(command.when?.() ?? true)) return null;
  return (
    <Button size="sm" onClick={() => run(id)}>
      {label}
    </Button>
  );
}

function FileButton({
  row,
  path,
  original,
  text,
  context,
}: {
  row: AgentOverviewRow;
  path: string;
  original: string;
  text: string;
  context: Context;
}) {
  const files = row.files;
  const open = useAction(
    `dashboard.diff:${row.id}:${path}`,
    "Open Changed File Diff",
    "Agents Dashboard",
    () => {
      if (files)
        context.editor.openRefDiff({
          root: files.root,
          path,
          original,
          base: files.base,
          head: "",
        });
    },
    !files || !local(row, context.editor),
  );
  return (
    <button
      type="button"
      className={styles.link}
      disabled={!local(row, context.editor)}
      onClick={open}
    >
      {text}
    </button>
  );
}

/** The mission's task graph, read when a mission agent is shown and when its row changes. */
function MissionTasks({
  row,
  context,
}: {
  row: AgentOverviewRow;
  context: Context;
}) {
  const [data, setData] = useState<MissionDetails>();
  const missionId = row.missionId;
  useEffect(() => {
    if (!missionId) return;
    let live = true;
    void context.editor.connection
      .call("missions.get", { missionId })
      .then((details) => {
        if (live) setData(details);
      })
      .catch(showError);
    return () => {
      live = false;
    };
  }, [context.editor.connection, missionId, row.updatedAt, row.missionStatus]);
  if (!data) return null;
  return (
    <section aria-label="Task dependencies">
      <h4>Task dependencies</h4>
      <MissionGraph
        data={data}
        selected={row.taskKey ?? undefined}
        commands={`dashboard.${missionId}`}
        select={(key) => {
          const target = dashboardStore
            .getState()
            .rows.find(
              (item) =>
                item.missionId === missionId &&
                item.taskKey === key &&
                item.role === "implementer",
            );
          if (target) dashboardStore.setState({ selected: target.id });
        }}
      />
    </section>
  );
}

export function AgentDetail({
  row,
  context,
  now,
}: {
  row: AgentOverviewRow;
  context: Context;
  now: number;
}) {
  const facts: [string, string][] = [
    ["State", stateText(row)],
    ["Agent", agentText(row)],
    ["Integration", row.integration ?? UNAVAILABLE],
    [
      "Role",
      row.role ??
        {
          standalone: "Session",
          mission: "Mission",
          arena: "Arena contestant",
          review: "Shadow review",
          devin: "Cloud session",
        }[row.source],
    ],
    [
      "Workspace",
      row.workspaceName ?? (row.workspaceId ? UNAVAILABLE : "None"),
    ],
    ["Environment", row.environment ?? UNAVAILABLE],
    ["Directory", row.worktree ?? row.cwd ?? UNAVAILABLE],
    ["Branch", row.branch ?? UNAVAILABLE],
    ["Mission", row.missionTitle ?? "None"],
    ["Elapsed", elapsedText(row, now)],
    ["Usage", usageText(row)],
    ["Last error", row.lastError ?? "None"],
  ];
  const files = row.files;
  return (
    <div className={styles.detailBody}>
      <h3>{row.task ?? "Task unavailable"}</h3>
      <div className={styles.toolbar} role="toolbar" aria-label="Agent actions">
        {canOpen(row, context) && (
          <Button
            size="sm"
            variant="primary"
            onClick={() => run("dashboard.openAgent")}
          >
            {row.source === "devin"
              ? "Open Devin"
              : row.missionId
                ? "Open Task"
                : "Open Session"}
          </Button>
        )}
        <CommandButton id="dashboard.cancelTurn" label="Cancel Turn" />
        <CommandButton id="dashboard.pauseMission" label="Pause Mission" />
        <CommandButton id="dashboard.resumeMission" label="Resume Mission" />
        <CommandButton id="dashboard.cancelMission" label="Cancel Mission…" />
        <CommandButton id="dashboard.handOff" label="Hand Off…" />
        <CommandButton id="dashboard.openTerminal" label="Open Terminal" />
      </div>
      {!local(row, context.editor) && row.workspaceId && (
        <p className={styles.muted}>
          This agent works in {row.workspaceName ?? "another workspace"}: open
          that workspace to see its session and files.
        </p>
      )}
      {row.pendingPermission && (
        <section aria-label="Permission request" className={styles.permission}>
          <h4>Waiting for approval</h4>
          <p>{row.pendingPermission.title}</p>
          <div className={styles.toolbar}>
            <Button
              size="sm"
              variant="primary"
              onClick={() => run("dashboard.allow")}
            >
              Allow
            </Button>
            <Button size="sm" onClick={() => run("dashboard.deny")}>
              Deny
            </Button>
          </div>
        </section>
      )}
      <dl className={styles.facts}>
        {facts.map(([name, value]) => (
          <div key={name}>
            <dt>{name}</dt>
            <dd>{value}</dd>
          </div>
        ))}
      </dl>
      <section aria-label="Milestones">
        <h4>Progress</h4>
        {row.milestones ? (
          <ol className={styles.steps}>
            {row.milestones.map((step) => (
              <li key={step.step} data-reached={step.reached}>
                <span>{step.reached ? "Done" : "Not yet"}</span>
                {stepName(step)}
              </li>
            ))}
          </ol>
        ) : (
          <p className={styles.muted}>
            No pipeline: the state above is all there is.
          </p>
        )}
      </section>
      <section aria-label="Recent actions">
        <h4>Recent actions</h4>
        {row.actions.length ? (
          <ul className={styles.list}>
            {row.actions.map((action) => (
              <li key={action.seq}>
                <span className={styles.muted}>
                  {new Date(action.ts).toLocaleTimeString()} ·{" "}
                  {action.kind.replace("_", " ")}
                </span>{" "}
                {action.title}
              </li>
            ))}
          </ul>
        ) : (
          <p className={styles.muted}>None recorded</p>
        )}
      </section>
      <section aria-label="Changed files">
        <h4>Files changed</h4>
        {!files ? (
          <p className={styles.muted}>{UNAVAILABLE}</p>
        ) : !files.files.length ? (
          <p className={styles.muted}>No changes in {files.root}</p>
        ) : (
          <ul className={styles.list}>
            {files.files.map((file) => (
              <li key={file.path}>
                <FileButton
                  row={row}
                  path={file.path}
                  original={file.origPath ?? file.path}
                  context={context}
                  text={`${file.status === "?" ? "new" : file.status} ${file.path}${
                    file.additions !== null || file.deletions !== null
                      ? ` +${file.additions ?? "?"} −${file.deletions ?? "?"}`
                      : ""
                  }`}
                />
              </li>
            ))}
            {files.truncated && (
              <li className={styles.muted}>More files are not listed.</li>
            )}
          </ul>
        )}
      </section>
      {row.validation && (
        <section aria-label="Validation">
          <h4>Validation</h4>
          <p>
            <code>{row.validation.command.join(" ")}</code>
            {" · "}
            {row.validation.timedOut
              ? "timed out"
              : row.validation.exitCode === null
                ? `exit code ${UNAVAILABLE}`
                : `exit code ${row.validation.exitCode}`}
            {" · "}
            {duration(row.validation.durationMs)}
          </p>
          {row.validation.outputTail && <pre>{row.validation.outputTail}</pre>}
        </section>
      )}
      {row.url && (
        <p className={styles.muted}>
          Cloud session: <code>{row.url}</code>
        </p>
      )}
      {row.missionId && local(row, context.editor) && (
        <MissionTasks row={row} context={context} />
      )}
    </div>
  );
}
