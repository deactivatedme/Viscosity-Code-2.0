import { useEffect, useRef, useState } from "react";
import { confirm } from "../../design/primitives/Dialog";
import { showError } from "../../shell/toasts";
import type { MissionFinishAction } from "../../protocol/generated/MissionFinishAction";
import type { MissionUI } from "./MissionUI";
import { ACCEPT, CANCEL, missionStore } from "./MissionUI";
import { MissionButton } from "./commandButton";
import { MissionGraph } from "./MissionGraph";
import { MissionPublish } from "./MissionPublish";
import { MissionPlan } from "./MissionPlan";
import { MissionTaskDetail } from "./MissionTaskDetail";
import { statusLabel, unapprovedMerges } from "./model";
import styles from "./missions.module.css";

export function MissionBoard({ ui, id }: { ui: MissionUI; id: string }) {
  const data = missionStore((state) => state.details[id]);
  const selected = missionStore((state) => state.selected[id]);
  const [height, setHeight] = useState(350);
  const [finishReason, setFinishReason] = useState("");
  const drag = useRef<{ y: number; height: number } | undefined>(undefined);
  const logTail = useRef<HTMLLIElement>(null);
  useEffect(() => {
    void ui.get(id).catch(showError);
  }, [ui, id]);
  useEffect(() => {
    logTail.current?.scrollIntoView({ block: "nearest" });
  }, [data?.log.length]);
  if (!data) return <div className={styles.content}>Loading mission…</div>;
  const { mission, tasks, log } = data;
  const task = tasks.find(({ key }) => key === selected) ?? tasks[0];
  const terminal = [
    "completed",
    "needs_attention",
    "failed",
    "cancelled",
  ].includes(mission.status);
  const disabled =
    mission.status !== "completed"
      ? "Only a completed mission can merge into its base"
      : finishReason;

  async function refreshFinish() {
    const { files, branch } = await ui.host.call("git.status", {
      root: ui.editor.workspace.rootPath,
    });
    setFinishReason(
      branch !== mission.baseRef
        ? `Switch the main worktree to ${mission.baseRef}`
        : files.length
          ? "The main worktree has uncommitted changes"
          : "",
    );
  }
  /** What was approved among the merged tasks, from the mission's audit rows. */
  async function approvals() {
    const merged = tasks.filter(({ status }) => status === "merged").length;
    const { entries } = await ui.host.call("audit.query", {
      actions: ["mission.merge"],
      text: id,
      limit: 1000,
    });
    const missing = unapprovedMerges(
      tasks,
      entries.filter(({ subject }) => subject === id),
    );
    return missing
      ? `${missing} of ${merged} merged tasks had neither a reviewer's approval nor your merge approval; they merged on their validation alone.`
      : `Each of the ${merged} merged tasks was approved by its reviewer or by you.`;
  }
  async function finish(action: MissionFinishAction) {
    const question =
      action === "discard"
        ? {
            title: "Discard this mission?",
            body: "The integration and task branches and their worktrees will be removed.",
            label: "Discard Mission",
          }
        : action === "merge_into_base"
          ? {
              title: `Merge into ${mission.baseRef}?`,
              body: `The mission's integration branch is merged into ${mission.baseRef} in the main worktree. ${await approvals()} The decision is recorded in the audit log.`,
              label: `Merge into ${mission.baseRef}`,
            }
          : undefined;
    if (
      question &&
      (await confirm({
        title: question.title,
        body: question.body,
        actions: [{ ...ACCEPT, label: question.label }, CANCEL],
        cancelId: CANCEL.id,
      })) !== ACCEPT.id
    )
      return;
    try {
      await ui.host.call("missions.finish", {
        missionId: id,
        action,
        confirm: question !== undefined,
      });
    } catch (error) {
      showError(error);
      await refreshFinish();
    }
  }

  return (
    <div className={styles.content} aria-label="Mission board">
      <div className={styles.board}>
        <header className={styles.boardHeader}>
          <h1>{mission.title}</h1>
          <span className={styles.pill} data-status={mission.status}>
            {statusLabel(mission.status)}
          </span>
          <span className={styles.muted}>
            {mission.merged}/{mission.total} merged
          </span>
          <div className={styles.actions}>
            {mission.plannerSessionId && (
              <MissionButton
                command={id + ".planner"}
                label="Open Planner Conversation"
                size="sm"
                action={() => ui.openConversation(mission.plannerSessionId)}
              />
            )}
            {["needs_attention", "failed"].includes(mission.status) &&
              tasks.length === 0 &&
              !mission.finishAction && (
                <MissionButton
                  command={id + ".replan"}
                  label="Plan Again"
                  action={async () => {
                    await ui.host.call("missions.replan", { missionId: id });
                  }}
                />
              )}
            {mission.status === "running" && (
              <MissionButton
                command={id + ".pause"}
                label="Pause"
                action={async () => {
                  await ui.host.call("missions.pause", { missionId: id });
                }}
              />
            )}
            {mission.status === "paused" && (
              <MissionButton
                command={id + ".resume"}
                label="Resume"
                action={async () => {
                  await ui.host.call("missions.resume", { missionId: id });
                }}
              />
            )}
            {!terminal && (
              <MissionButton
                command={id + ".cancel"}
                label="Cancel"
                action={async () => {
                  if (
                    (await confirm({
                      title: "Cancel this mission?",
                      body: "Active turns will stop and task worktrees will be kept.",
                      actions: [
                        { ...ACCEPT, label: "Cancel Mission" },
                        { id: "back", label: "Go back" },
                      ],
                      cancelId: "back",
                    })) === ACCEPT.id
                  )
                    await ui.host.call("missions.cancel", { missionId: id });
                }}
              />
            )}
            {terminal && !mission.finishAction && (
              <details
                className={styles.finish}
                onToggle={(event) => {
                  if (event.currentTarget.open)
                    void refreshFinish().catch(showError);
                }}
              >
                <summary>Finish ▾</summary>
                <div>
                  <MissionButton
                    command={id + ".finish.merge"}
                    label={`Merge into ${mission.baseRef}`}
                    disabled={!!disabled}
                    title={disabled}
                    action={() => finish("merge_into_base")}
                  />
                  <MissionButton
                    command={id + ".finish.keep"}
                    label="Keep branch"
                    action={() => finish("keep_branch")}
                  />
                  <MissionButton
                    command={id + ".finish.discard"}
                    label="Discard…"
                    action={() => finish("discard")}
                  />
                  <MissionPublish mission={mission} tasks={tasks} />
                </div>
              </details>
            )}
            {mission.finishAction && (
              <span className={styles.muted}>
                Finished · {statusLabel(mission.finishAction)}
              </span>
            )}
            {mission.finishAction === "keep_branch" && (
              <MissionPublish mission={mission} tasks={tasks} />
            )}
          </div>
        </header>
        <details className={styles.disclosure}>
          <summary>Goal</summary>
          <p>{mission.goal}</p>
        </details>
        {mission.error && (
          <p className={styles.notice} role="alert">
            {mission.error}
          </p>
        )}
        {mission.status === "awaiting_plan_approval" &&
          tasks.length > 0 &&
          tasks.length === mission.total && <MissionPlan data={data} ui={ui} />}
        {mission.planRaw && (
          <details className={styles.disclosure}>
            <summary>Planner’s answer</summary>
            <pre>{mission.planRaw}</pre>
          </details>
        )}
        {tasks.length > 0 && (
          <MissionGraph
            data={data}
            selected={task?.key}
            select={(key) => ui.selectTask(id, key)}
          />
        )}
        {task && (
          <>
            <div
              role="separator"
              aria-label="Resize task details"
              aria-orientation="horizontal"
              className={styles.splitter}
              tabIndex={0}
              aria-valuemin={180}
              aria-valuemax={640}
              aria-valuenow={height}
              onKeyDown={(event) => {
                if (["ArrowUp", "ArrowDown"].includes(event.key)) {
                  event.preventDefault();
                  setHeight((height) =>
                    Math.min(
                      640,
                      Math.max(
                        180,
                        height + (event.key === "ArrowDown" ? 10 : -10),
                      ),
                    ),
                  );
                }
              }}
              onPointerDown={(event) => {
                drag.current = { y: event.clientY, height };
                event.currentTarget.setPointerCapture(event.pointerId);
              }}
              onPointerMove={(event) => {
                if (drag.current)
                  setHeight(
                    Math.min(
                      640,
                      Math.max(
                        180,
                        drag.current.height + event.clientY - drag.current.y,
                      ),
                    ),
                  );
              }}
              onLostPointerCapture={() => {
                drag.current = undefined;
              }}
            />
            <div className={styles.detail} style={{ maxHeight: height }}>
              <MissionTaskDetail
                key={task.key}
                ui={ui}
                mission={mission}
                task={task}
                log={log}
              />
            </div>
          </>
        )}
        <details className={styles.disclosure}>
          <summary>Mission log</summary>
          <ol className={styles.log}>
            {log.map((entry, index) => (
              <li
                key={entry.seq}
                ref={index === log.length - 1 ? logTail : undefined}
              >
                <time>{new Date(entry.ts).toLocaleTimeString()}</time>
                {entry.taskKey && <code>{entry.taskKey}</code>}
                {entry.message}
              </li>
            ))}
          </ol>
        </details>
      </div>
    </div>
  );
}
