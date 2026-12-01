import { useEffect, useRef } from "react";
import { Button } from "../../design/primitives/controls";
import { showMenu } from "../../design/primitives/Menu";
import type { Mission } from "../../protocol/generated/Mission";
import { registerCommand, runCommand } from "../../shell/commands";
import { showError } from "../../shell/toasts";
import { missionStore } from "./MissionUI";
import type { MissionUI } from "./MissionUI";
import { relativeTime, statusLabel } from "./model";
import type { MissionQueueItem } from "../../protocol/generated/MissionQueueItem";

const QUEUE_LABEL = {
  plan_approval: "Plan approval",
  merge_approval: "Merge approval",
  out_of_scope: "Out-of-scope changes",
  permission: "Permission request",
} as const;
import styles from "./missions.module.css";

export function MissionSidebar({ ui }: { ui: MissionUI }) {
  const missions = missionStore((state) => state.missions);
  const queue = missionStore((state) => state.queue);
  const target = useRef<Mission | undefined>(undefined);
  const waiting = useRef<MissionQueueItem | undefined>(undefined);
  useEffect(() => {
    const a = registerCommand({
      id: "missions.row.open",
      category: "Missions",
      title: "Open",
      hidden: true,
      run: () => {
        if (target.current) ui.open(target.current.id);
      },
    });
    const b = registerCommand({
      id: "missions.row.delete",
      category: "Missions",
      title: "Delete",
      hidden: true,
      when: () =>
        !!target.current &&
        (target.current.finishAction !== null ||
          target.current.status === "cancelled"),
      run: () => {
        if (target.current) return ui.remove(target.current).catch(showError);
      },
    });
    const c = registerCommand({
      id: "missions.queue.open",
      category: "Missions",
      title: "Open Waiting Item",
      hidden: true,
      run: async () => {
        const item = waiting.current;
        if (!item) return;
        if (item.kind === "permission")
          await ui.openConversation(item.sessionId);
        else ui.open(item.missionId, item.taskKey ?? undefined);
      },
    });
    return () => {
      a();
      b();
      c();
    };
  }, [ui]);
  return (
    <section aria-label="Missions view" className={styles.sidebar}>
      <header>
        <h2>Missions</h2>
        <Button
          size="sm"
          variant="primary"
          onClick={() => void runCommand("missions.new")}
        >
          New Mission
        </Button>
      </header>
      {queue.length > 0 && (
        <section aria-label="Waiting on you" className={styles.queue}>
          <h3>Waiting on you</h3>
          {queue.map((item) => {
            const text = `${QUEUE_LABEL[item.kind]} · ${item.missionTitle}${item.taskTitle ? ` · ${item.taskTitle}` : ""}`;
            return item.workspaceId === ui.editor.workspace.id ? (
              <button
                key={`${item.kind}.${item.missionId}.${item.taskKey ?? ""}`}
                type="button"
                className={styles.sidebarRow}
                onClick={() => {
                  waiting.current = item;
                  void runCommand("missions.queue.open");
                }}
              >
                <span>{text}</span>
                <small>{item.detail}</small>
              </button>
            ) : (
              <div
                key={`${item.kind}.${item.missionId}.${item.taskKey ?? ""}`}
                className={styles.sidebarRow}
              >
                <span>{text}</span>
                <small>In another workspace · {item.detail}</small>
              </div>
            );
          })}
        </section>
      )}
      {missions.map((mission) => (
        <button
          key={mission.id}
          type="button"
          className={styles.sidebarRow}
          onClick={() => {
            target.current = mission;
            void runCommand("missions.row.open");
          }}
          onContextMenu={(event) => {
            event.preventDefault();
            event.currentTarget.focus();
            target.current = mission;
            showMenu({ x: event.clientX, y: event.clientY }, [
              { command: "missions.row.open" },
              { command: "missions.row.delete" },
            ]);
          }}
        >
          <span>{mission.title}</span>
          <small>
            {statusLabel(mission.status)} · {mission.merged}/{mission.total} ·{" "}
            {relativeTime(mission.updatedAt)}
          </small>
        </button>
      ))}
    </section>
  );
}
