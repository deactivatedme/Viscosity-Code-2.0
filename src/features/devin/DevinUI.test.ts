import { afterEach, expect, test } from "vitest";
import type { HostConnection } from "../../host/connection";
import type { DevinMessage } from "../../protocol/generated/DevinMessage";
import type { DevinSession } from "../../protocol/generated/DevinSession";
import { devinStore, DevinUI } from "./DevinUI";

const session = (updatedAt: string) =>
  ({
    id: "local",
    accountId: "a",
    sessionId: "devin-1",
    updatedAt,
  }) as DevinSession;
const note = (n: number): DevinMessage => ({
  eventId: `event-${n}`,
  source: "devin",
  message: `message ${n}`,
  createdAt: null,
});

/** A DevinUI over a host whose timeline is `timeline`, paged as the conformance server does. */
function open(timeline: DevinMessage[]) {
  const handlers = new Map<string, (payload: unknown) => void>();
  const reads: (string | undefined)[] = [];
  let current = session("t1");
  const host = {
    kind: "ws",
    call: (
      method: string,
      params: { after?: string; first?: number; message?: string },
    ) => {
      if (method === "devin.messages") {
        reads.push(params.after);
        const start = Number(params.after ?? 0);
        const end = Math.min(start + (params.first ?? 50), timeline.length);
        return Promise.resolve({
          items: timeline.slice(start, end),
          endCursor: end < timeline.length ? String(end) : null,
          hasNextPage: end < timeline.length,
          total: timeline.length,
        });
      }
      if (method === "devin.getSession") return Promise.resolve(current);
      if (method === "devin.sendMessage") {
        timeline.push({ ...note(timeline.length), source: "user" });
        current = session("t3");
        return Promise.resolve(current);
      }
      return Promise.resolve({ accounts: [], sessions: [] });
    },
    on: (event: string, handler: (payload: unknown) => void) => {
      handlers.set(event, handler);
      return () => handlers.delete(event);
    },
    close() {},
  } as unknown as HostConnection;
  const ui = new DevinUI(host);
  const emit = (updatedAt: string) =>
    handlers.get("devin.sessionChanged")?.({ session: session(updatedAt) });
  return { ui, reads, emit };
}

let current: DevinUI | undefined;
afterEach(() => current?.dispose());

test("a change notice reads only the last page, and only when the session moved", async () => {
  const timeline = Array.from({ length: 150 }, (_, n) => note(n));
  const { ui, reads, emit } = open(timeline);
  current = ui;
  await ui.open({ accountId: "a", sessionId: "devin-1" });
  expect(reads).toEqual([undefined, "100"]);
  expect(devinStore.getState().messages).toHaveLength(150);

  emit("t1");
  await new Promise((resolve) => setTimeout(resolve));
  expect(reads).toHaveLength(2);

  timeline.push(note(150), note(151));
  emit("t2");
  await new Promise((resolve) => setTimeout(resolve));
  expect(reads).toEqual([undefined, "100", "100"]);
  expect(devinStore.getState().messages.map(({ eventId }) => eventId)).toEqual(
    timeline.map(({ eventId }) => eventId),
  );

  // Sending reads the last page once; the notice that follows reads nothing more.
  await ui.send("Use main.");
  emit("t3");
  await new Promise((resolve) => setTimeout(resolve));
  expect(reads).toEqual([undefined, "100", "100", "100"]);
  expect(devinStore.getState().messages).toHaveLength(153);
});

test("opening another session never reads it with the previous session's cursor", async () => {
  const timelines: Record<string, DevinMessage[]> = {
    "devin-1": Array.from({ length: 150 }, (_, n) => note(n)),
    "devin-2": Array.from({ length: 60 }, (_, n) => note(1000 + n)),
  };
  const handlers = new Map<string, (payload: unknown) => void>();
  const reads: string[] = [];
  const other = (updatedAt: string) =>
    ({
      id: "local-2",
      accountId: "a",
      sessionId: "devin-2",
      updatedAt,
    }) as DevinSession;
  const host = {
    kind: "ws",
    call: async (
      method: string,
      params: { sessionId: string; after?: string; first?: number },
    ) => {
      if (method === "devin.messages") {
        reads.push(`${params.sessionId}@${params.after ?? "start"}`);
        // A read that continues from a cursor answers later than a fresh one.
        if (params.after)
          await new Promise((resolve) => setTimeout(resolve, 30));
        const timeline = timelines[params.sessionId] ?? [];
        const start = Number(params.after ?? 0);
        const end = Math.min(start + (params.first ?? 50), timeline.length);
        return {
          items: timeline.slice(start, end),
          endCursor: end < timeline.length ? String(end) : null,
          hasNextPage: end < timeline.length,
          total: timeline.length,
        };
      }
      if (method === "devin.getSession") {
        if (params.sessionId === "devin-1") return session("t1");
        // The host announces the newer state before its reply arrives.
        handlers.get("devin.sessionChanged")?.({ session: other("t9") });
        return other("t9");
      }
      return { accounts: [], sessions: [] };
    },
    on: (event: string, handler: (payload: unknown) => void) => {
      handlers.set(event, handler);
      return () => handlers.delete(event);
    },
    close() {},
  } as unknown as HostConnection;
  const ui = new DevinUI(host);
  current = ui;
  await ui.open({ accountId: "a", sessionId: "devin-1" });
  ui.close();
  devinStore.setState({ tracked: [other("t0")] });
  await ui.open({ accountId: "a", sessionId: "devin-2" });
  await new Promise((resolve) => setTimeout(resolve, 100));
  expect(reads.filter((read) => read.startsWith("devin-2"))).not.toContain(
    "devin-2@100",
  );
  expect(devinStore.getState().messages).toHaveLength(60);
});
