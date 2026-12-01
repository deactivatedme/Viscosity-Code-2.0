import { afterEach, expect, test } from "vitest";
import { eventListeners, HostError } from "../../host/connection";
import type { HostConnection } from "../../host/connection";
import { remoteStore, RemoteUI } from "./RemoteUI";
import { remoteTerminalStore } from "./remoteTerminals";
import { duration } from "./ServerDetails";
import { errorText } from "../../shell/toasts";

/** A host that answers each method from `answers`; a missing one answers `[]`. */
function fakeHost(answers: Record<string, (params: unknown) => unknown>) {
  const listeners = eventListeners();
  const host = {
    kind: "ws",
    call: (method: string, params: unknown) =>
      Promise.resolve().then(() => answers[method]?.(params) ?? []),
    on: listeners.on,
    close() {},
  } as unknown as HostConnection;
  return { host, emit: listeners.emit };
}
afterEach(() => {
  remoteTerminalStore.setState({ tabs: [], active: undefined });
  remoteStore.setState({ diagnostics: {}, latency: {} });
});

test("SSH terminals still running in the host get their tabs back after a reload", async () => {
  const { host } = fakeHost({
    "servers.list": () => [{ id: "s", options: { name: "Build box" } }],
    "servers.connections": () => [
      { connectionId: "c", serverId: "s", state: "connected" },
      { connectionId: "gone", serverId: "other", state: "reconnecting" },
    ],
    "servers.terminal.list": (params) =>
      (params as { connectionId: string }).connectionId === "c"
        ? [
            { connectionId: "c", terminalId: "t1" },
            { connectionId: "c", terminalId: "t2" },
          ]
        : [{ connectionId: "gone", terminalId: "never" }],
  });
  // One of them already has a tab, as after a reconnect without a reload.
  remoteTerminalStore.setState({
    tabs: [{ connectionId: "c", terminalId: "t1", label: "mine" }],
    active: "t1",
  });
  const ui = new RemoteUI(host);
  await expect.poll(() => remoteTerminalStore.getState().tabs.length).toBe(2);
  expect(remoteTerminalStore.getState()).toMatchObject({
    tabs: [
      { terminalId: "t1", label: "mine" },
      { connectionId: "c", terminalId: "t2", label: "Build box: shell" },
    ],
    active: "t1",
  });
  ui.dispose();
});

test("a failed remote action shows its cause, detail and fix, and a success clears them", async () => {
  const { host, emit } = fakeHost({});
  const ui = new RemoteUI(host);
  const diagnostic = {
    kind: "workdir_invalid",
    summary: "Remote directory is not usable",
    detail: "/srv/app does not exist",
    suggestion: "Enter the path of a directory that exists on the server.",
  };
  const failure = new HostError("not_found", diagnostic.summary, diagnostic);
  await expect(ui.guard("s", () => Promise.reject(failure))).rejects.toBe(
    failure,
  );
  expect(remoteStore.getState().diagnostics.s).toEqual(diagnostic);
  // Where only a toast reports it, the toast carries the detail and the fix as well.
  expect(errorText(failure)).toBe(
    "Remote directory is not usable: /srv/app does not exist. Enter the path of a directory that exists on the server.",
  );
  // An error without a diagnostic is thrown on and leaves nothing stale behind.
  const plain = new Error("socket closed");
  expect(errorText(plain)).toBe("socket closed");
  await expect(ui.guard("s", () => Promise.reject(plain))).rejects.toBe(plain);
  expect(remoteStore.getState().diagnostics.s).toBeUndefined();
  ui.diagnose("s", diagnostic);
  await expect(ui.guard("s", () => Promise.resolve(7))).resolves.toBe(7);
  expect(remoteStore.getState().diagnostics.s).toBeUndefined();

  // Round trips the host measures while connected are kept per server.
  emit("servers.latency", {
    connectionId: "c",
    serverId: "s",
    measuredAt: "2026-12-01T00:00:00Z",
    sshMs: 12,
    helloMs: null,
  });
  expect(remoteStore.getState().latency.s).toMatchObject({
    sshMs: 12,
    helloMs: null,
  });
  ui.dispose();
});

test("uptime is shown in days, hours and minutes", () => {
  expect(duration(59)).toBe("0h 0m");
  expect(duration(3 * 3600 + 5 * 60)).toBe("3h 5m");
  expect(duration(2 * 86_400 + 3600 + 61)).toBe("2d 1h 1m");
});
