import { expect, test, vi } from "vitest";
import type { EditorSession } from "../features/editor/EditorSession";
import { missionStore, MissionUI } from "../features/missions/MissionUI";
import { remoteStore, RemoteUI } from "../features/remote/RemoteUI";
import { remoteTerminalStore } from "../features/remote/remoteTerminals";
import {
  connectSettings,
  getSetting,
} from "../features/settings/settingsStore";
import { eventListeners } from "./connection";
import type { HostConnection } from "./connection";

/** A host that answers each method from `answers` and records what was asked. */
function fakeHost(answers: Record<string, (params: unknown) => unknown>) {
  const listeners = eventListeners();
  const calls: string[] = [];
  const host = {
    kind: "ws",
    call: (method: string, params: unknown) => {
      calls.push(method);
      return Promise.resolve(answers[method]?.(params) ?? {});
    },
    on: listeners.on,
    close() {},
  } as unknown as HostConnection;
  return { host, calls, lost: () => listeners.emit("host.eventsLost", {}) };
}
const bytes = (text: string) => btoa(text);

test("missions reload the list and every open mission after lost events", async () => {
  let status = "running";
  const mission = () => ({ id: "m1", workspaceId: "w", status });
  const { host, calls, lost } = fakeHost({
    "missions.list": () => ({ missions: [mission()] }),
    "missions.get": () => ({ mission: mission(), log: [], tasks: [] }),
  });
  const ui = new MissionUI(
    host,
    { workspace: { id: "w", state: {} } } as unknown as EditorSession,
    () => undefined,
  );
  await ui.get("m1");
  // `missions.changed` for the completion was dropped by the transport.
  status = "completed";
  calls.length = 0;
  lost();
  await expect
    .poll(() => missionStore.getState().details.m1?.mission.status)
    .toBe("completed");
  expect(missionStore.getState().missions[0].status).toBe("completed");
  expect(calls.sort()).toEqual(["missions.get", "missions.list"]);
  ui.dispose();
});

test("connection states are read again and SSH terminals replay from their offset", async () => {
  let state = "connected";
  let output = "abc";
  const { host, calls, lost } = fakeHost({
    "servers.list": () => [],
    "tunnels.list": () => [],
    "servers.connections": () => [
      { connectionId: "c", serverId: "s", state, reason: null },
    ],
    "servers.terminal.spawn": () => ({ connectionId: "c", terminalId: "t" }),
    "servers.terminal.attach": () => ({
      dataBase64: bytes(output),
      offset: 0,
      nextOffset: output.length,
    }),
  });
  const ui = new RemoteUI(host);
  await expect.poll(() => remoteStore.getState().states.s?.state).toBe(state);
  await ui.terminals.open("c", "shell");
  const written: string[] = [];
  vi.stubGlobal("requestAnimationFrame", (run: () => void) => run());
  ui.terminals.bind("t", {
    focus() {},
    write: (data) =>
      written.push(
        typeof data === "string" ? data : String.fromCharCode(...data),
      ),
  });
  await expect.poll(() => written.join("")).toBe("abc");

  // `servers.state` and the terminal's next output were dropped by the transport.
  state = "reconnecting";
  output = "abcdef";
  calls.length = 0;
  lost();
  await expect
    .poll(() => remoteStore.getState().states.s?.state)
    .toBe("reconnecting");
  await expect.poll(() => written.join("")).toBe("abcdef");
  expect(calls).toContain("servers.connections");
  ui.dispose();
  vi.unstubAllGlobals();
  remoteTerminalStore.setState({ tabs: [], active: undefined });
});

test("settings are read again after lost events", async () => {
  let size = 14;
  const { host, lost } = fakeHost({
    "settings.getAll": () => ({ values: { "editor.fontSize": size } }),
  });
  await connectSettings(host);
  expect(getSetting("editor.fontSize")).toBe(14);
  size = 19;
  lost();
  await expect.poll(() => getSetting("editor.fontSize")).toBe(19);
});
