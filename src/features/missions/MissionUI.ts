import { create } from "zustand";
import { confirm } from "../../design/primitives/Dialog";
import type { HostConnection } from "../../host/connection";
import type { AgentUI } from "../agents/AgentUI";
import type { EditorSession } from "../editor/EditorSession";
import type { Mission } from "../../protocol/generated/Mission";
import type { MissionDetails } from "../../protocol/generated/MissionDetails";
import type { MissionTask } from "../../protocol/generated/MissionTask";
import type { MissionQueueItem } from "../../protocol/generated/MissionQueueItem";
import { registerCommand } from "../../shell/commands";
import { showError, showToast } from "../../shell/toasts";
import { MissionAttention } from "./attention";
import { logEvent, taskEvent } from "./model";

type State = {
  missions: Mission[];
  details: Record<string, MissionDetails | undefined>;
  selected: Record<string, string | undefined>;
  /** Everything waiting on the user, across missions of every workspace. */
  queue: MissionQueueItem[];
  error?: string;
};
const empty: State = {
  missions: [],
  details: {},
  selected: {},
  queue: [],
  error: undefined,
};
export const missionStore = create<State>(() => empty);
export const CANCEL = { id: "cancel", label: "Cancel" };
export const ACCEPT = {
  id: "yes",
  label: "Continue",
  variant: "primary",
} as const;

export class MissionUI {
  private alive = true;
  private stops: (() => void)[] = [];
  private attention = new MissionAttention();
  private queued = new Map<string, number>();
  private queueTimer: ReturnType<typeof setTimeout> | undefined;

  constructor(
    readonly host: HostConnection,
    readonly editor: EditorSession,
    private agents: () => AgentUI | undefined,
  ) {
    missionStore.setState(empty);
    this.stops = [
      registerCommand({
        id: "missions.new",
        title: "New Mission",
        category: "Missions",
        run: () => editor.openMission(),
      }),
      host.on("missions.changed", ({ mission }) => {
        this.refreshQueue();
        if (!this.alive || mission.workspaceId !== editor.workspace.id) return;
        missionStore.setState((state) => {
          const prior = state.details[mission.id];
          return {
            missions: [
              mission,
              ...state.missions.filter((item) => item.id !== mission.id),
            ],
            details: prior
              ? { ...state.details, [mission.id]: { ...prior, mission } }
              : state.details,
          };
        });
        if (
          mission.finishAction ||
          ["completed", "failed", "cancelled"].includes(mission.status)
        ) {
          this.attention.clearMission(mission.id);
        } else {
          this.attention.update(
            mission.id,
            "",
            mission.status === "awaiting_plan_approval" ? "plan" : undefined,
            () =>
              showToast(`${mission.title} is ready for plan approval.`, {
                kind: "attention",
                action: {
                  label: "Review plan",
                  run: () => this.open(mission.id),
                },
              }),
          );
        }
      }),
      host.on("missions.taskChanged", (event) => {
        this.refreshQueue();
        if (
          !this.alive ||
          !missionStore
            .getState()
            .missions.some((m) => m.id === event.missionId)
        )
          return;
        const id = event.missionId;
        missionStore.setState((state) => {
          const prior = state.details[id];
          return prior
            ? { details: { ...state.details, [id]: taskEvent(prior, event) } }
            : {};
        });
        const task = event.task;
        const condition = task.waitingForPermission
          ? "permission"
          : task.status === "awaiting_merge_approval"
            ? "merge"
            : undefined;
        this.attention.update(id, task.key, condition, () =>
          showToast(`${task.title} needs your attention.`, {
            kind: "attention",
            action: { label: "Open task", run: () => this.open(id, task.key) },
          }),
        );
      }),
      host.on("missions.log", (event) => {
        if (!this.alive) return;
        const id = event.missionId;
        missionStore.setState((state) => {
          const prior = state.details[id];
          return prior
            ? { details: { ...state.details, [id]: logEvent(prior, event) } }
            : {};
        });
        if (
          ["plan", "plan_updated"].includes(event.entry.kind) &&
          missionStore.getState().details[id]
        ) {
          clearTimeout(this.queued.get(id));
          this.queued.set(
            id,
            window.setTimeout(() => {
              this.queued.delete(id);
              void this.get(id).catch(showError);
            }, 20),
          );
        }
      }),
      // The transport dropped events: reload the list and every mission that is open.
      host.on("host.eventsLost", () => {
        this.refreshQueue();
        void this.list().catch(showError);
        for (const id of Object.keys(missionStore.getState().details))
          void this.get(id).catch(showError);
      }),
    ];
    void this.list().catch(showError);
    this.refreshQueue();
  }

  /** Reads the review queue again, once for a burst of mission events. */
  refreshQueue() {
    if (!this.alive) return;
    clearTimeout(this.queueTimer);
    this.queueTimer = setTimeout(() => {
      void this.host
        .call("missions.queue", {})
        .then(({ items }) => {
          if (this.alive) missionStore.setState({ queue: items });
        })
        .catch(showError);
    }, 50);
  }

  async list() {
    const { missions } = await this.host.call("missions.list", {
      workspaceId: this.editor.workspace.id,
    });
    if (this.alive) missionStore.setState({ missions });
  }

  async get(id: string) {
    const data = await this.host.call("missions.get", { missionId: id });
    if (this.alive)
      missionStore.setState((state) => {
        const previous = state.details[id];
        if ((previous?.log.at(-1)?.seq ?? 0) > (data.log.at(-1)?.seq ?? 0))
          return {};
        return { details: { ...state.details, [id]: data } };
      });
  }

  open(id: string, key?: string) {
    if (!this.alive) return;
    if (key) this.selectTask(id, key);
    this.editor.openMission(id);
  }

  selectTask(id: string, key: string) {
    missionStore.setState((state) => ({
      selected: { ...state.selected, [id]: key },
    }));
  }

  async openConversation(session: string | null) {
    if (session) await this.agents()?.select(session);
  }

  async conversation(task: MissionTask, review = false) {
    const session = review ? task.reviewSessionId : task.sessionId;
    await this.openConversation(session);
  }

  async remove(mission: Mission) {
    if (
      (await confirm({
        title: `Delete ${mission.title}?`,
        body: "Its worktrees, branches, and mission record will be removed.",
        actions: [{ ...ACCEPT, label: "Delete Mission" }, CANCEL],
        cancelId: CANCEL.id,
      })) !== ACCEPT.id
    )
      return;
    await this.host.call("missions.delete", {
      missionId: mission.id,
      confirm: true,
    });
    this.attention.clearMission(mission.id);
    this.editor.closeMission(mission.id);
    await this.list();
  }

  dispose() {
    this.alive = false;
    this.attention.clear();
    this.stops.forEach((stop) => stop());
    for (const timer of this.queued.values()) clearTimeout(timer);
    clearTimeout(this.queueTimer);
    missionStore.setState(empty);
  }
}
