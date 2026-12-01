import { create } from "zustand";
import type { HostConnection } from "../../host/connection";
import type { AgentOverviewRow } from "../../protocol/generated/AgentOverviewRow";
import { showError } from "../../shell/toasts";
import { merge } from "./model";

type State = {
  /** One summary row per agent; details are read when one is shown. */
  rows: AgentOverviewRow[];
  hasMore: boolean;
  loaded: boolean;
  selected?: string;
};
const IDS_PER_CALL = 200;

export const dashboardStore = create<State>(() => ({
  rows: [],
  hasMore: false,
  loaded: false,
}));

export function selectedRow() {
  const { rows, selected } = dashboardStore.getState();
  return rows.find(({ id }) => id === selected);
}

/** Keeps the dashboard's rows current from `agents.overviewChanged`; it never polls. */
export class DashboardData {
  private alive = true;
  private stops: (() => void)[];
  private ids = new Set<string>();
  private missions = new Set<string>();
  private arenas = new Set<string>();
  private timer: ReturnType<typeof setTimeout> | undefined;
  /**
   * Every read runs after the one before it: the host answers each from a snapshot, so an
   * older answer can never land after a newer one.
   */
  private queue: Promise<unknown> = Promise.resolve();

  constructor(readonly host: HostConnection) {
    dashboardStore.setState({ rows: [], hasMore: false, loaded: false });
    this.stops = [
      host.on(
        "agents.overviewChanged",
        ({ ids, missionIds, arenaIds, reload }) => {
          if (reload) return void this.load().catch(showError);
          ids.forEach((id) => this.ids.add(id));
          missionIds.forEach((id) => this.missions.add(id));
          arenaIds.forEach((id) => this.arenas.add(id));
          clearTimeout(this.timer);
          this.timer = setTimeout(
            () => void this.serial(() => this.refresh()).catch(showError),
            50,
          );
        },
      ),
      host.on(
        "agents.sessionsCleared",
        () => void this.load().catch(showError),
      ),
      host.on("host.eventsLost", () => void this.load().catch(showError)),
    ];
  }

  private serial<T>(read: () => Promise<T>): Promise<T> {
    const next = this.queue.then(read);
    this.queue = next.catch(() => undefined);
    return next;
  }

  private pendingLoad: Promise<void> | undefined;

  /** Full reloads waiting behind a running read collapse into one: each reads everything. */
  load() {
    return (this.pendingLoad ??= this.serial(() => {
      this.pendingLoad = undefined;
      return this.read();
    }));
  }

  private async read() {
    const page = await this.host.call("agents.overview", {});
    if (!this.alive) return;
    dashboardStore.setState({
      rows: page.rows,
      hasMore: page.hasMore,
      loaded: true,
    });
  }

  /** The next page, after the oldest session row shown. */
  more() {
    return this.serial(() => this.next());
  }

  private async next() {
    const last = dashboardStore
      .getState()
      .rows.findLast(({ source }) => source !== "devin");
    if (!last) return;
    const page = await this.host.call("agents.overview", {
      before: last.createdAt,
      beforeId: last.id,
    });
    if (!this.alive) return;
    dashboardStore.setState((state) => ({
      rows: merge(state.rows, page.rows),
      hasMore: page.hasMore,
    }));
  }

  /** Reads again the rows the host named, and the rows of the missions and arenas it named. */
  private async refresh() {
    const { missions, arenas } = this;
    const ids = new Set(this.ids);
    this.ids = new Set();
    this.missions = new Set();
    this.arenas = new Set();
    for (const row of dashboardStore.getState().rows)
      if (
        (row.missionId && missions.has(row.missionId)) ||
        (row.arenaId && arenas.has(row.arenaId))
      )
        ids.add(row.id);
    const asked = [...ids];
    // The host answers at most `IDS_PER_CALL` ids at once.
    for (let start = 0; start < asked.length; start += IDS_PER_CALL) {
      const chunk = asked.slice(start, start + IDS_PER_CALL);
      const page = await this.host.call("agents.overview", { ids: chunk });
      if (!this.alive) return;
      dashboardStore.setState((state) => ({
        // An asked id missing from a complete answer is a deleted agent.
        rows: merge(state.rows, page.rows, page.hasMore ? undefined : chunk),
      }));
    }
  }

  dispose() {
    this.alive = false;
    clearTimeout(this.timer);
    this.stops.forEach((stop) => stop());
  }
}
