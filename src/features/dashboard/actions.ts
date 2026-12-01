import { confirm } from "../../design/primitives/Dialog";
import type { AgentOverviewRow } from "../../protocol/generated/AgentOverviewRow";
import {
  listCommands,
  registerCommand,
  runCommand,
} from "../../shell/commands";
import type { AgentUI } from "../agents/AgentUI";
import type { EditorSession } from "../editor/EditorSession";
import { ACCEPT, type MissionUI } from "../missions/MissionUI";
import { selectedRow } from "./DashboardData";
import { isActive } from "./model";

export type Context = {
  editor: EditorSession;
  agents?: AgentUI;
  missions?: MissionUI;
};

/** Rows of another workspace are shown; their session and files open in that workspace. */
export function local(row: AgentOverviewRow, editor: EditorSession) {
  return row.workspaceId === editor.workspace.id;
}

export function canOpen(row: AgentOverviewRow, context: Context) {
  if (row.source === "devin") return true;
  if (!local(row, context.editor)) return false;
  return row.missionId ? !!context.missions : !!context.agents;
}

export async function openAgent(row: AgentOverviewRow, context: Context) {
  if (row.source === "devin") {
    context.editor.openUtility("devin");
  } else if (row.missionId && context.missions) {
    context.missions.open(row.missionId, row.taskKey ?? undefined);
  } else if (row.sessionId && context.agents) {
    await context.agents.select(row.sessionId);
  }
}

/** Waits until a command another view registers is available, for at most a second. */
async function available(id: string) {
  for (let frame = 0; frame < 60; frame++) {
    const command = listCommands().find((item) => item.id === id);
    if (command && (command.when?.() ?? true)) return true;
    await new Promise((resolve) => requestAnimationFrame(resolve));
  }
  return false;
}

/**
 * The dashboard's actions on the selected agent. Each is a command; the buttons, the palette
 * and keybindings run them. They ask for the same confirmation the mission board and the
 * conversation ask for.
 */
export function registerDashboardCommands(context: Context) {
  const { editor, agents } = context;
  const host = editor.connection;
  const row = selectedRow;
  const session = () => {
    const current = row();
    return current?.sessionId && current.source !== "devin"
      ? current
      : undefined;
  };
  const commands = [
    {
      id: "dashboard.openAgent",
      title: "Open Selected Agent",
      when: () => {
        const current = row();
        return !!current && canOpen(current, context);
      },
      run: async () => {
        const current = row();
        if (current) await openAgent(current, context);
      },
    },
    {
      id: "dashboard.allow",
      title: "Allow Selected Agent's Permission Request",
      when: () => !!session()?.pendingPermission,
      run: async () => {
        const current = session();
        if (current?.sessionId && current.pendingPermission)
          await host.call("agents.respondPermission", {
            sessionId: current.sessionId,
            requestId: current.pendingPermission.requestId,
            decision: "allow",
          });
      },
    },
    {
      id: "dashboard.deny",
      title: "Deny Selected Agent's Permission Request",
      when: () => !!session()?.pendingPermission,
      run: async () => {
        const current = session();
        if (current?.sessionId && current.pendingPermission)
          await host.call("agents.respondPermission", {
            sessionId: current.sessionId,
            requestId: current.pendingPermission.requestId,
            decision: "deny",
          });
      },
    },
    {
      id: "dashboard.pauseMission",
      title: "Pause Selected Agent's Mission",
      when: () => row()?.missionStatus === "running",
      run: async () => {
        const missionId = row()?.missionId;
        if (missionId) await host.call("missions.pause", { missionId });
      },
    },
    {
      id: "dashboard.resumeMission",
      title: "Resume Selected Agent's Mission",
      when: () => row()?.missionStatus === "paused",
      run: async () => {
        const missionId = row()?.missionId;
        if (missionId) await host.call("missions.resume", { missionId });
      },
    },
    {
      id: "dashboard.cancelMission",
      title: "Cancel Selected Agent's Mission…",
      when: () =>
        ["planning", "awaiting_plan_approval", "running", "paused"].includes(
          row()?.missionStatus ?? "",
        ),
      run: async () => {
        const missionId = row()?.missionId;
        if (
          missionId &&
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
          await host.call("missions.cancel", { missionId });
      },
    },
    {
      // A mission task's turn: the task stops as cancelled, as with the board's Stop Turn.
      id: "dashboard.cancelTurn",
      title: "Cancel Selected Agent's Turn",
      when: () => {
        const current = session();
        return !!current && isActive(current);
      },
      run: async () => {
        const sessionId = session()?.sessionId;
        if (sessionId) await host.call("agents.cancel", { sessionId });
      },
    },
    {
      id: "dashboard.handOff",
      title: "Hand Off Selected Agent…",
      when: () => {
        const current = session();
        return (
          !!current && !!agents && local(current, editor) && !isActive(current)
        );
      },
      run: async () => {
        const sessionId = session()?.sessionId;
        if (!sessionId || !agents) return;
        await agents.select(sessionId);
        if (!(await available("agents.handoff.manual")))
          throw new Error(
            "Hand off is unavailable: the agent panel did not open this session, or its turn is still running.",
          );
        await runCommand("agents.handoff.manual");
      },
    },
    {
      id: "dashboard.openTerminal",
      title: "Open Terminal in Selected Agent's Directory",
      when: () => {
        const current = session();
        return (
          !!current &&
          !!agents &&
          local(current, editor) &&
          !!(current.worktree ?? current.cwd)
        );
      },
      run: async () => {
        const current = session();
        const cwd = current?.worktree ?? current?.cwd;
        if (cwd && agents) await agents.openTerminal(cwd);
      },
    },
  ];
  const stops = commands.map((command) =>
    registerCommand({ ...command, category: "Agents Dashboard" }),
  );
  return () => stops.forEach((stop) => stop());
}
