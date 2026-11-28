import { useEffect } from "react";
import type { HostConnection } from "../../host/connection";
import type { AgentSession } from "../../protocol/generated/AgentSession";
import { showError, showToast } from "../../shell/toasts";
import { getSetting, setSetting, useSetting } from "../settings/settingsStore";
import { shouldNotify } from "./model";
import type { NoticeKind, NoticeTarget } from "./model";
import { chime, listenForNoticeClicks, notify, permission } from "./platform";

function enabled(kind: NoticeKind) {
  return shouldNotify(
    {
      enabled: getSetting("notifications.enabled"),
      onTurnFinished: getSetting("notifications.onTurnFinished"),
      onNeedsAttention: getSetting("notifications.onNeedsAttention"),
    },
    !document.hidden && document.hasFocus(),
    kind,
  );
}

export function NotificationHost({
  host,
  open,
}: {
  host: HostConnection;
  open(target: NoticeTarget): void;
}) {
  const on = useSetting("notifications.enabled");
  useEffect(() => {
    if (!on) return;
    let live = true;
    let unlisten: (() => void) | undefined;
    const sessions = new Map<string, AgentSession>();
    const failed = new Set<string>();
    const missionStates = new Map<string, string>();
    const missionWorkspaces = new Map<string, string>();
    const checked = permission(host.kind);
    void checked
      .then(async (allowed) => {
        if (!live) return;
        if (!allowed) {
          await setSetting("notifications.enabled", false);
          if (live)
            showToast(
              "Notifications are off because permission is unavailable.",
              { kind: "error" },
            );
          return;
        }
        const stop = await listenForNoticeClicks(host.kind, open);
        if (live) unlisten = stop;
        else stop();
      })
      .catch(showError);

    async function publish(
      kind: NoticeKind,
      title: string,
      body: string,
      target: NoticeTarget,
    ) {
      if (!enabled(kind) || !(await checked) || !live || !enabled(kind)) return;
      notify(host.kind, title, body, target, open);
      if (getSetting("notifications.sound")) void chime().catch(showError);
    }
    async function agent(id: string, kind: NoticeKind, body: string) {
      if (!enabled(kind)) return;
      const session =
        sessions.get(id) ??
        (await host.call("agents.getSession", { sessionId: id, limit: 1 }))
          .session;
      await publish(kind, session.title, body, {
        kind: "session",
        id,
        workspaceId: session.workspaceId,
      });
    }
    const stops = [
      host.on("agents.sessionChanged", ({ session }) =>
        sessions.set(session.id, session),
      ),
      host.on("agents.event", ({ sessionId, event }) => {
        if (event.type === "userMessage") {
          failed.delete(sessionId);
          return;
        }
        if (event.type === "error" && !failed.has(sessionId)) {
          failed.add(sessionId);
          void agent(
            sessionId,
            "failed",
            event.message.split(/\r?\n/, 1)[0] || "Failed",
          ).catch(showError);
        }
        if (
          event.type === "turnCompleted" &&
          !failed.has(sessionId) &&
          event.stopReason !== "cancelled"
        )
          void agent(
            sessionId,
            event.isError ? "failed" : "finished",
            event.isError ? "Failed" : "Finished",
          ).catch(showError);
        if (event.type === "permissionRequested")
          void agent(
            sessionId,
            "permission",
            `Permission requested · ${event.toolName}`,
          ).catch(showError);
      }),
      host.on("missions.changed", ({ mission }) => {
        missionWorkspaces.set(mission.id, mission.workspaceId);
        const prior = missionStates.get(mission.id);
        missionStates.set(mission.id, mission.status);
        if (prior === mission.status) return;
        if (
          mission.status === "awaiting_plan_approval" ||
          mission.status === "needs_attention"
        ) {
          const planning = mission.status === "awaiting_plan_approval";
          void publish(
            planning ? "plan" : "attention",
            mission.title,
            planning ? "Plan approval required" : "Needs attention",
            {
              kind: "mission",
              id: mission.id,
              workspaceId: mission.workspaceId,
            },
          ).catch(showError);
        }
      }),
      host.on("missions.taskChanged", ({ missionId, task }) => {
        const key = `${missionId}:${task.key}`,
          prior = missionStates.get(key);
        missionStates.set(key, task.status);
        if (
          task.status !== "awaiting_merge_approval" ||
          prior === task.status ||
          !enabled("merge")
        )
          return;
        void (async () => {
          const workspaceId =
            missionWorkspaces.get(missionId) ??
            (await host.call("missions.get", { missionId })).mission
              .workspaceId;
          await publish("merge", task.title, "Merge approval required", {
            kind: "mission",
            id: missionId,
            workspaceId,
          });
        })().catch(showError);
      }),
    ];
    return () => {
      live = false;
      unlisten?.();
      for (const stop of stops) stop();
    };
  }, [host, on, open]);
  return null;
}
