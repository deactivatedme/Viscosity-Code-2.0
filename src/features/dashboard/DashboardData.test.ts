import { afterEach, expect, test, vi } from "vitest";
import { eventListeners } from "../../host/connection";
import type { HostConnection } from "../../host/connection";
import type { AgentOverview } from "../../protocol/generated/AgentOverview";
import type { AgentOverviewParams } from "../../protocol/generated/AgentOverviewParams";
import type { AgentOverviewRow } from "../../protocol/generated/AgentOverviewRow";
import { DashboardData, dashboardStore } from "./DashboardData";

const row = (id: string, extra: Partial<AgentOverviewRow> = {}) =>
  ({
    id,
    source: "mission",
    lifecycle: "running",
    ...extra,
  }) as AgentOverviewRow;

/** A host whose `agents.overview` answers only when the test says so. */
function fakeHost() {
  const listeners = eventListeners();
  const asked: {
    params: AgentOverviewParams;
    answer: (page: AgentOverview) => void;
  }[] = [];
  const host = {
    kind: "ws",
    call: (_method: string, params: AgentOverviewParams) =>
      new Promise<AgentOverview>((answer) => asked.push({ params, answer })),
    on: listeners.on,
    close() {},
  } as unknown as HostConnection;
  const changed = (
    event: Partial<Record<"ids" | "missionIds" | "arenaIds", string[]>>,
  ) =>
    listeners.emit("agents.overviewChanged", {
      ids: [],
      missionIds: [],
      arenaIds: [],
      reload: false,
      ...event,
    });
  return { host, asked, emit: listeners.emit, changed };
}

afterEach(() => vi.useRealTimers());

test("an older answer never replaces a newer one", async () => {
  vi.useFakeTimers();
  const { host, asked, changed } = fakeHost();
  const data = new DashboardData(host);
  dashboardStore.setState({ rows: [row("a")], loaded: true });
  changed({ ids: ["a"] });
  await vi.advanceTimersByTimeAsync(60);
  changed({ ids: ["a"] });
  await vi.advanceTimersByTimeAsync(60);
  // The second read waits for the first: the host answers them in order.
  expect(asked).toHaveLength(1);
  asked[0].answer({
    rows: [row("a", { lifecycle: "running" })],
    hasMore: false,
  });
  await vi.advanceTimersByTimeAsync(0);
  expect(asked).toHaveLength(2);
  asked[1].answer({
    rows: [row("a", { lifecycle: "completed" })],
    hasMore: false,
  });
  await vi.advanceTimersByTimeAsync(0);
  expect(dashboardStore.getState().rows[0].lifecycle).toBe("completed");
  data.dispose();
});

test("many named rows are read in calls of at most 200 ids and none is dropped", async () => {
  vi.useFakeTimers();
  const { host, asked, changed } = fakeHost();
  const data = new DashboardData(host);
  const rows = Array.from({ length: 250 }, (_, i) =>
    row(`s${i}`, { missionId: "m" }),
  );
  dashboardStore.setState({ rows, loaded: true });
  changed({ missionIds: ["m"] });
  await vi.advanceTimersByTimeAsync(60);
  expect(asked[0].params.ids).toHaveLength(200);
  asked[0].answer({ rows: rows.slice(0, 200), hasMore: false });
  await vi.advanceTimersByTimeAsync(0);
  expect(asked[1].params.ids).toHaveLength(50);
  // The second answer is missing s249: that agent was deleted.
  asked[1].answer({ rows: rows.slice(200, 249), hasMore: false });
  await vi.advanceTimersByTimeAsync(0);
  expect(dashboardStore.getState().rows).toHaveLength(249);
  data.dispose();
});

test("an incomplete answer drops nothing; arenas name their rows; reload reads all", async () => {
  vi.useFakeTimers();
  const { host, asked, changed, emit } = fakeHost();
  const data = new DashboardData(host);
  dashboardStore.setState({
    rows: [
      row("c1", { arenaId: "a1" }),
      row("c2", { arenaId: "a1" }),
      row("x"),
    ],
    loaded: true,
  });
  changed({ arenaIds: ["a1"] });
  await vi.advanceTimersByTimeAsync(60);
  expect(asked[0].params.ids).toEqual(["c1", "c2"]);
  asked[0].answer({
    rows: [row("c1", { arenaId: "a1", lifecycle: "completed" })],
    hasMore: true,
  });
  await vi.advanceTimersByTimeAsync(0);
  expect(
    dashboardStore.getState().rows.map(({ id, lifecycle }) => [id, lifecycle]),
  ).toEqual([
    ["c1", "completed"],
    ["c2", "running"],
    ["x", "running"],
  ]);
  emit("agents.overviewChanged", {
    ids: [],
    missionIds: [],
    arenaIds: [],
    reload: true,
  });
  await vi.advanceTimersByTimeAsync(0);
  expect(asked[1].params).toEqual({});
  data.dispose();
});

test("full reloads waiting behind a running read collapse into one", async () => {
  vi.useFakeTimers();
  const { host, asked, emit } = fakeHost();
  const data = new DashboardData(host);
  emit("host.eventsLost", {});
  await vi.advanceTimersByTimeAsync(0);
  expect(asked).toHaveLength(1);
  // Three more arrive while the first read runs: one read follows it, not three.
  for (let i = 0; i < 3; i++) emit("host.eventsLost", {});
  asked[0].answer({ rows: [row("a")], hasMore: false });
  await vi.advanceTimersByTimeAsync(0);
  asked[1]?.answer({ rows: [row("a")], hasMore: false });
  await vi.advanceTimersByTimeAsync(0);
  expect(asked).toHaveLength(2);
  data.dispose();
});
