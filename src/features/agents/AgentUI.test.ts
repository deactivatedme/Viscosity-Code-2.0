import { afterEach, expect, test, vi } from "vitest";
import type { HostConnection } from "../../host/connection";
import type { AgentEvent } from "../../protocol/generated/AgentEvent";
import type { AgentEventEntry } from "../../protocol/generated/AgentEventEntry";
import type { AgentSession } from "../../protocol/generated/AgentSession";
import type { EditorSession } from "../editor/EditorSession";
import { connectSettings } from "../settings/settingsStore";
import { agentStore, AgentUI, EVENT_WINDOW } from "./AgentUI";
import { conversation } from "./conversation";

const session = { id: "s", workspaceId: "w", lastSeq: 0 } as AgentSession;
const stored = (seq: number, event: AgentEvent): AgentEventEntry => ({
  seq,
  ts: "2026-01-01T00:00:00Z",
  event,
});
const user = (seq: number) =>
  stored(seq, { type: "userMessage", text: `prompt ${seq}`, context: [] });
const message = (seq: number, messageId: string, text: string) =>
  stored(seq, { type: "assistantMessage", messageId, text });

/** An AgentUI over a host that stores `log` and answers `agents.getSession` from it. */
function open(log: AgentEventEntry[], selected?: string) {
  const handlers = new Map<string, (payload: unknown) => void>();
  const requests: unknown[] = [];
  /** While set, answers to `agents.getSession` wait for it. */
  const hold: { at?: Promise<void> } = {};
  const host = {
    kind: "ws",
    call: (method: string, params: Record<string, number | undefined>) => {
      if (method !== "agents.getSession")
        return Promise.resolve({
          adapters: [],
          sessions: [session],
          values: {},
        });
      requests.push(params);
      const { afterSeq, beforeSeq, limit = 300 } = params;
      const match = log.filter(
        ({ seq }) => seq > (afterSeq ?? 0) && seq < (beforeSeq ?? Infinity),
      );
      const answer = Promise.resolve({
        session,
        events:
          afterSeq === undefined ? match.slice(-limit) : match.slice(0, limit),
      });
      return hold.at ? hold.at.then(() => answer) : answer;
    },
    on: (event: string, handler: (payload: unknown) => void) => {
      handlers.set(event, handler);
      return () => handlers.delete(event);
    },
    close() {},
  } as unknown as HostConnection;
  const ui = new AgentUI(
    host,
    {
      workspace: { id: "w", state: { agents: { selected } } },
    } as unknown as EditorSession,
    () => undefined,
  );
  return {
    ui,
    requests,
    hold,
    emit: (event: string, payload: unknown) => handlers.get(event)?.(payload),
    live: (entry: AgentEventEntry | { seq: null; event: AgentEvent }) =>
      handlers.get("agents.event")?.({
        ts: "2026-01-01T00:00:00Z",
        ...entry,
        sessionId: "s",
      }),
  };
}
const seqs = () => agentStore.getState().events.map(({ seq }) => seq);
const texts = () =>
  conversation(agentStore.getState().events).flatMap((item) =>
    item.kind === "assistant" ? [item.text] : [],
  );
let ui: AgentUI | undefined;
afterEach(() => ui?.dispose());

test("selecting the displayed session again keeps streamed text single", async () => {
  const log = [user(1)];
  const page = open(log);
  ui = page.ui;
  await ui.select("s", false);
  page.live({
    seq: null,
    event: { type: "assistantDelta", messageId: "m", text: "Hel" },
  });
  page.live({
    seq: null,
    event: { type: "assistantDelta", messageId: "m", text: "lo" },
  });
  log.push(message(2, "m", "Hello"));
  page.live(log[1]);
  const before = agentStore.getState().events;
  await ui.select("s", false);
  await ui.select("s", false);
  expect(agentStore.getState().events).toBe(before);
  expect(texts()).toEqual(["Hello"]);
  // A persisted event delivered twice is applied once.
  page.live(log[1]);
  expect(agentStore.getState().events).toBe(before);
});

test("after lost events it refetches from the last sequence number", async () => {
  const log = [user(1), message(2, "a", "one")];
  const page = open(log);
  ui = page.ui;
  await ui.select("s", false);
  log.push(user(3), message(4, "b", "two"));
  page.emit("host.eventsLost", { count: 2 });
  await expect.poll(seqs).toEqual([1, 2, 3, 4]);
  expect(page.requests.at(-1)).toMatchObject({ sessionId: "s", afterSeq: 2 });
  expect(texts()).toEqual(["one", "two"]);
});

test("Show earlier pages backwards from the oldest loaded event", async () => {
  const log = Array.from({ length: 2500 }, (_, index) => user(index + 1));
  const page = open(log);
  ui = page.ui;
  await ui.select("s", false);
  expect(seqs()).toHaveLength(700);
  await ui.earlier();
  expect(page.requests.at(-1)).toMatchObject({ beforeSeq: 1801, limit: 1000 });
  await ui.earlier();
  expect(page.requests.at(-1)).toMatchObject({ beforeSeq: 801, limit: 1000 });
  expect(seqs()).toEqual(log.map(({ seq }) => seq));
  // Everything is loaded: no request is made for what does not exist.
  const made = page.requests.length;
  await ui.earlier();
  expect(page.requests).toHaveLength(made);
});

test("lost events while the first page is loading do not page from the start", async () => {
  const log = Array.from({ length: 3000 }, (_, index) => user(index + 1));
  const page = open(log);
  ui = page.ui;
  let release = () => {};
  page.hold.at = new Promise((resolve) => (release = resolve));
  const selecting = ui.select("s", false);
  page.emit("host.eventsLost", { count: 9 });
  release();
  await selecting;
  await expect.poll(seqs).toHaveLength(700);
  // The newest page, twice: never a page from sequence 0 that would leave a hole.
  expect(page.requests).toEqual([
    { sessionId: "s", limit: 700 },
    { sessionId: "s", limit: 700 },
  ]);
  expect(seqs()[0]).toBe(2301);
});

test("a delta that arrives between the loss and the refetch stays behind the gap", async () => {
  const log = [user(1), message(2, "a", "one")];
  const page = open(log);
  ui = page.ui;
  await ui.select("s", false);
  // The transport dropped the next prompt and the start of its answer.
  log.push(user(3));
  let release = () => {};
  page.hold.at = new Promise((resolve) => (release = resolve));
  page.emit("host.eventsLost", { count: 2 });
  page.live({
    seq: null,
    event: { type: "assistantDelta", messageId: "b", text: "wo" },
  });
  release();
  await expect.poll(seqs).toEqual([1, 2, 3, null]);
  log.push(message(4, "b", "two"));
  page.live(log[3]);
  expect(texts()).toEqual(["one", "two"]);
  expect(
    conversation(agentStore.getState().events).map(({ kind }) => kind),
  ).toEqual(["user", "assistant", "user", "assistant"]);
});

test("a view that opens the same session again resumes from its last sequence number", async () => {
  const log = Array.from({ length: 900 }, (_, index) => user(index + 1));
  const first = open(log);
  await first.ui.select("s", false);
  await first.ui.earlier();
  first.live({
    seq: null,
    event: { type: "assistantDelta", messageId: "m", text: "cut off" },
  });
  expect(seqs()).toHaveLength(901);
  // The connection was replaced (a reconnect): the shell builds a new view.
  first.ui.dispose();
  log.push(message(901, "m", "finished while away"));
  const second = open(log, "s");
  ui = second.ui;
  await expect.poll(seqs).toHaveLength(901);
  // Only what came after the last loaded event was asked for, and the text streamed
  // before the drop is not shown as if it were the whole message.
  expect(second.requests).toEqual([
    { sessionId: "s", afterSeq: 900, limit: 20000 },
  ]);
  expect(seqs()).toEqual(log.map(({ seq }) => seq));
  expect(texts()).toEqual(["finished while away"]);
});

test("the timeline reaches an event older than the newest page", async () => {
  const log = Array.from({ length: 45_000 }, (_, index) => user(index + 1));
  const page = open(log);
  ui = page.ui;
  // Focusing an event opens the agent panel, which is a setting.
  await connectSettings(page.ui.host);
  vi.stubGlobal("requestAnimationFrame", (run: () => void) => run());
  await ui.focusTimeline("s", 7);
  vi.unstubAllGlobals();
  expect(agentStore.getState().focusSeq).toBe(7);
  expect(seqs()[0]).toBe(1);
  // Reading back keeps the pages read (the oldest) within twice the window.
  expect(seqs()).toHaveLength(2 * EVENT_WINDOW);
  expect(page.requests).toEqual([
    { sessionId: "s", limit: EVENT_WINDOW },
    ...[40001, 35001, 30001, 25001, 20001, 15001, 10001, 5001].map(
      (beforeSeq) => ({ sessionId: "s", beforeSeq, limit: EVENT_WINDOW }),
    ),
  ]);
});

test("a scroll report while the timeline pages back does not cut the jump short", async () => {
  const log = Array.from({ length: 20_000 }, (_, index) => user(index + 1));
  const page = open(log);
  ui = page.ui;
  await connectSettings(page.ui.host);
  // The conversation mounts and auto-scrolls to the bottom while the first page is read.
  Object.defineProperty(page.hold, "at", {
    get: () =>
      page.requests.length === 2
        ? Promise.resolve().then(() => page.ui.follow(true))
        : undefined,
  });
  vi.stubGlobal("requestAnimationFrame", (run: () => void) => run());
  await ui.focusTimeline("s", 7);
  vi.unstubAllGlobals();
  expect(agentStore.getState().focusSeq).toBe(7);
  expect(seqs()[0]).toBe(1);
  expect(page.requests).toHaveLength(4);
});

test("a timeline jump whose session was replaced meanwhile focuses nothing", async () => {
  const log = Array.from({ length: 20_000 }, (_, index) => user(index + 1));
  const page = open(log);
  ui = page.ui;
  await connectSettings(page.ui.host);
  // The getter is read twice per answer; the user picks the other session once.
  let switched: Promise<void> | undefined;
  Object.defineProperty(page.hold, "at", {
    get: () =>
      page.requests.length === 1
        ? (switched ??= Promise.resolve().then(
            () => void page.ui.select("other", false),
          ))
        : undefined,
  });
  await ui.focusTimeline("s", 7);
  // Only the two selections were read: the other session was not paged back.
  expect(page.requests).toHaveLength(2);
  expect(agentStore.getState().focusSeq).toBeUndefined();
});

test("a page that comes back after switching away and back is not merged", async () => {
  const log = Array.from({ length: 2_000 }, (_, index) => user(index + 1));
  const page = open(log);
  ui = page.ui;
  await page.ui.select("s", false);
  let release = () => {};
  page.hold.at = new Promise((resolve) => (release = resolve));
  const stale = page.ui.earlier();
  page.hold.at = undefined;
  await page.ui.select("other", false);
  await page.ui.select("s", false);
  release();
  expect(await stale).toBe(false);
  expect(seqs()).toEqual(log.slice(-700).map(({ seq }) => seq));
});

test("returning to the latest output reloads the newest page and retries after a failure", async () => {
  const log = Array.from({ length: 30_000 }, (_, index) => user(index + 1));
  const page = open(log);
  ui = page.ui;
  await connectSettings(page.ui.host);
  vi.stubGlobal("requestAnimationFrame", (run: () => void) => run());
  await ui.focusTimeline("s", 7);
  vi.unstubAllGlobals();
  // The window kept the oldest pages; live output is held back.
  expect(seqs()[0]).toBe(1);
  page.live(user(30_001));
  expect(seqs().at(-1)).toBeLessThan(30_001);
  log.push(user(30_001));
  const calls = page.requests.length;
  page.hold.at = Promise.reject(new Error("offline"));
  page.hold.at.catch(() => {});
  page.ui.follow(true);
  await vi.waitFor(() => expect(agentStore.getState().following).toBe(false));
  expect(seqs()[0]).toBe(1);
  page.hold.at = undefined;
  page.ui.follow(true);
  await vi.waitFor(() => expect(seqs().at(-1)).toBe(30_001));
  expect(seqs()).toHaveLength(EVENT_WINDOW);
  // The newest page, then what came after it: not a walk through the gap.
  expect(page.requests.slice(calls + 1)).toEqual([
    { sessionId: "s", limit: EVENT_WINDOW },
    { sessionId: "s", afterSeq: 30_001, limit: 20000 },
  ]);
});

test("the view is recovering while it reads the events it missed, and only then", async () => {
  const log = [user(1), message(2, "m", "one")];
  const view = open(log);
  await view.ui.select("s");
  expect(agentStore.getState().recovering).toBe(false);
  let release = () => {};
  view.hold.at = new Promise((resolve) => (release = resolve));
  log.push(message(3, "n", "two"));
  view.emit("host.eventsLost", { count: 1 });
  expect(agentStore.getState().recovering).toBe(true);
  release();
  await vi.waitFor(() => expect(agentStore.getState().recovering).toBe(false));
  expect(seqs()).toEqual([1, 2, 3]);
  view.ui.dispose();
});

test("a change event keeps the branch that was read with the session", async () => {
  const view = open([]);
  await view.ui.list("");
  // The list learned of the session from an event; the opened session was read with Git.
  agentStore.setState({
    sessions: [session],
    selected: { ...session, branch: "main", worktree: "/work/side" },
  });
  view.emit("agents.sessionChanged", {
    session: { ...session, lifecycle: "running" },
  });
  expect(agentStore.getState().sessions[0]).toMatchObject({
    lifecycle: "running",
    branch: "main",
    worktree: "/work/side",
  });
  view.ui.dispose();
});

test("sending waits for an adapter probe that is in flight", async () => {
  const calls: string[] = [];
  const cli = (state: string) => ({
    descriptor: { id: "claude-acp", kind: "acp", capabilities: {} },
    status: { installed: true, auth: { state } },
  });
  let release = () => {};
  let probes = 0;
  const host = {
    kind: "ws",
    call: (method: string) => {
      calls.push(method);
      if (method !== "agents.adapters")
        return Promise.resolve({ sessions: [], values: {} });
      // The refresh (the user just signed in) answers only when released.
      return ++probes === 1
        ? Promise.resolve({ adapters: [cli("unauthenticated")] })
        : new Promise((resolve) => {
            release = () => resolve({ adapters: [cli("authenticated")] });
          });
    },
    on: () => () => {},
    close() {},
  } as unknown as HostConnection;
  ui = new AgentUI(
    host,
    {
      workspace: { id: "w", state: { agents: {} } },
    } as unknown as EditorSession,
    () => undefined,
  );
  await vi.waitFor(() =>
    expect(agentStore.getState().adapters).toHaveLength(1),
  );
  agentStore.setState({
    selected: { ...session, adapterId: "claude-acp" },
  });
  void ui.refresh();
  const sent = ui.send("Continue", []);
  release();
  expect(await sent).toBe(true);
  expect(calls).toContain("agents.send");
  expect(agentStore.getState().error).toBeUndefined();
});

test("a new chat waits for an adapter probe that is in flight", async () => {
  const handlers = new Map<string, (payload: unknown) => void>();
  const calls: string[] = [];
  const cli = {
    descriptor: { id: "claude-acp", kind: "acp", capabilities: {} },
    status: { installed: true },
  };
  let release = () => {};
  let probes = 0;
  const host = {
    kind: "ws",
    call: (method: string) => {
      calls.push(method);
      if (method !== "agents.adapters")
        return Promise.resolve({
          ...session,
          session,
          events: [],
          sessions: [],
          values: {},
        });
      // The second probe (an account was added) answers only when released.
      return ++probes === 1
        ? Promise.resolve({ adapters: [cli] })
        : new Promise((resolve) => {
            release = () => resolve({ adapters: [cli] });
          });
    },
    on: (event: string, handler: (payload: unknown) => void) => {
      handlers.set(event, handler);
      return () => handlers.delete(event);
    },
    close() {},
  } as unknown as HostConnection;
  ui = new AgentUI(
    host,
    {
      workspace: { id: "w", state: { agents: {} } },
    } as unknown as EditorSession,
    () => undefined,
  );
  await vi.waitFor(() =>
    expect(agentStore.getState().adapters).toHaveLength(1),
  );
  handlers.get("accounts.changed")?.({});
  const created = ui.create();
  await new Promise((resolve) => setTimeout(resolve, 20));
  expect(calls).not.toContain("agents.createSession");
  release();
  await created;
  expect(calls).toContain("agents.createSession");
});

test("50,000 streamed events never grow the store beyond the window", async () => {
  const page = open([user(1)]);
  ui = page.ui;
  await ui.select("s", false);
  for (let seq = 2; seq <= 50_001; seq++)
    page.live(message(seq, `m${seq}`, `line ${seq}`));
  const events = agentStore.getState().events;
  expect(events.length).toBe(EVENT_WINDOW);
  // The newest are kept, in order; the oldest page back in on demand.
  expect(events.at(-1)?.seq).toBe(50_001);
  expect(events[0]?.seq).toBe(50_001 - EVENT_WINDOW + 1);
  // Reading further back keeps at most twice the window, and keeps the oldest (the ones
  // being read): the newest wait for the user to return to the latest output.
  ui.follow(false);
  const head = agentStore.getState().events[0]?.seq;
  for (let seq = 50_002; seq <= 70_001; seq++)
    page.live(message(seq, `m${seq}`, `line ${seq}`));
  expect(agentStore.getState().events.length).toBe(2 * EVENT_WINDOW);
  expect(agentStore.getState().events[0]?.seq).toBe(head);
});

/** A host log of `count` assistant messages after a first prompt. */
const longLog = (count: number) => [
  user(1),
  ...Array.from({ length: count }, (_, index) =>
    message(index + 2, `m${index + 2}`, `line ${index + 2}`),
  ),
];

test("catching up after a large gap keeps only the window", async () => {
  const log = [user(1)];
  const page = open(log);
  ui = page.ui;
  await ui.select("s", false);
  log.push(...longLog(50_000).slice(1));
  await ui.sync();
  expect(agentStore.getState().events.length).toBe(EVENT_WINDOW);
  expect(seqs().at(-1)).toBe(50_001);
  expect(seqs()[0]).toBe(50_001 - EVENT_WINDOW + 1);
});

test("selecting a session with a long history keeps only the window", async () => {
  const page = open(longLog(30_000));
  ui = page.ui;
  await ui.select("s", false, 20_000);
  expect(agentStore.getState().events.length).toBe(EVENT_WINDOW);
  expect(seqs().at(-1)).toBe(30_001);
});

test("reading back pages earlier events in and catches up on return", async () => {
  const log = longLog(30_000);
  const page = open(log);
  ui = page.ui;
  await ui.select("s", false);
  ui.follow(false);
  for (let pages = 0; pages < 20; pages++) await ui.earlier();
  // The pages read stay loaded; the newest were dropped to keep the bound.
  expect(agentStore.getState().events.length).toBe(2 * EVENT_WINDOW);
  const head = seqs()[0];
  expect(head).toBe(30_001 - 700 - 20 * 1000 + 1);
  // Events that stream in while the view is behind wait for the catch-up.
  log.push(message(30_002, "late", "late"));
  page.live(log.at(-1)!);
  expect(seqs()).not.toContain(30_002);
  ui.follow(true);
  await vi.waitFor(() => expect(seqs().at(-1)).toBe(30_002));
  expect(agentStore.getState().events.length).toBe(EVENT_WINDOW);
  // Back at the bottom, the window holds the newest events without a gap.
  expect(seqs()[0]).toBe(30_002 - EVENT_WINDOW + 1);
});
