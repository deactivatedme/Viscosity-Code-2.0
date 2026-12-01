// @vitest-environment jsdom
import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
  within,
} from "@testing-library/react";
import { afterEach, expect, test, vi } from "vitest";
import { eventListeners, HostError } from "../../host/connection";
import type { HostConnection } from "../../host/connection";
import type { ServerFacts } from "../../protocol/generated/ServerFacts";
import type { ServerProfile } from "../../protocol/generated/ServerProfile";
import type { ServerState } from "../../protocol/generated/ServerState";
import { LOCAL_HOST, remoteStore, RemoteUI } from "./RemoteUI";
import type { RemoteNavigation } from "./RemoteUI";
import { ServerView } from "./RemoteView";

const profile = {
  id: "s",
  options: {
    name: "Build box",
    host: "build.example",
    port: 22,
    username: "dev",
    authMethod: "agent",
    helperMode: "persistent",
    defaultDir: null,
  },
} as ServerProfile;
const state = {
  connectionId: "c",
  serverId: "s",
  state: "connected",
  diagnostic: null,
  reason: null,
} as ServerState;
// A server that is not Linux reports only what `uname` says.
const facts = {
  readAt: "2026-12-01T00:00:00Z",
  os: "Darwin",
  arch: "arm64",
  hostname: "build",
  distribution: null,
  cpuCount: null,
  load: null,
  memoryTotalKib: null,
  memoryAvailableKib: null,
  diskTotalKib: null,
  diskAvailableKib: null,
  uptimeSecs: null,
  dataDiskTotalKib: null,
  dataDiskAvailableKib: null,
  latencyMs: 9,
} as ServerFacts;
const notAttached = new HostError(
  "unavailable",
  "No remote workspace is attached",
  {
    kind: "helper_not_attached",
    summary: "No remote workspace is attached",
    detail: "The remote service is reached through an open remote workspace.",
    suggestion: "Open a remote workspace on this server first.",
  },
);

afterEach(() => {
  cleanup();
  vi.useRealTimers();
  remoteStore.setState({
    profiles: [],
    states: {},
    facts: {},
    latency: {},
    diagnostics: {},
    tunnels: [],
  });
});

/** A host that answers from `answers` and counts and records what it is asked. */
function stub() {
  const calls: Record<string, number> = {};
  const asked: [string, unknown][] = [];
  const answers: Record<string, () => unknown> = {
    "servers.list": () => [profile],
    "servers.connections": () => [state],
    "servers.probe": () => facts,
    "servers.latency": () => ({
      connectionId: "c",
      serverId: "s",
      measuredAt: "2026-12-01T00:00:01Z",
      sshMs: 12,
      helloMs: null,
    }),
    "servers.tools": () => ({
      readAt: "2026-12-01T00:00:01Z",
      searchPath: ["/usr/bin"],
      userSession: null,
      tools: [
        {
          name: "git",
          kind: "runtime",
          path: "/usr/bin/git",
          version: null,
          diagnostic: null,
        },
      ],
    }),
    "servers.processes": () => {
      throw notAttached;
    },
    "servers.helperStatus": () => ({ installed: false, running: false }),
    "servers.daemonStatus": () => ({ running: false }),
  };
  const listeners = eventListeners();
  const host = {
    kind: "ws",
    call: (method: string, params: unknown) =>
      Promise.resolve().then(() => {
        calls[method] = (calls[method] ?? 0) + 1;
        asked.push([method, params]);
        return answers[method]?.() ?? [];
      }),
    on: listeners.on,
    close() {},
  } as unknown as HostConnection;
  return { calls, asked, answers, listeners, host };
}

function show(ui: RemoteUI, id = "s") {
  remoteStore.setState({ profiles: [profile], states: { s: state } });
  render(
    <ServerView
      id={id}
      navigation={{ local: ui } as RemoteNavigation}
      attach={async () => {}}
      close={() => {}}
    />,
  );
}

async function fact(label: string) {
  const overview = within(
    await screen.findByRole("region", { name: "Server overview" }),
  );
  return (await overview.findByText(label)).nextElementSibling?.textContent;
}

test("the server view reads each fact once and shows measured values or Unavailable", async () => {
  const { calls, listeners, host } = stub();
  const ui = new RemoteUI(host);
  show(ui);
  expect(await fact("SSH round trip")).toBe("12 ms");
  expect(await fact("Remote service round trip (host.hello)")).toBe(
    "Unavailable",
  );
  expect(await fact("Uptime")).toBe("Unavailable");
  expect(await fact("Load")).toBe("Unavailable");
  expect(await fact("Data directory disk available (KiB)")).toBe("Unavailable");
  expect(await fact("OS")).toBe("Darwin");
  // Found without a version: the version is not known, not invented.
  const git = within((await screen.findByText("/usr/bin/git")).closest("tr")!);
  expect(git.getByText("Unavailable")).toBeTruthy();
  // No remote workspace: the list says why, with the fix, instead of an empty table.
  const processes = await screen.findByRole("region", {
    name: "Remote processes",
  });
  expect(processes.textContent).toContain(
    "Unavailable. No remote workspace is attached. The remote service is reached through an open remote workspace. Open a remote workspace on this server first.",
  );

  // A measurement the host publishes later updates the view without reading the rest again.
  await act(async () => {
    listeners.emit("servers.latency", {
      connectionId: "c",
      serverId: "s",
      measuredAt: "2026-12-01T00:00:31Z",
      sshMs: 14,
      helloMs: 21,
    });
    ui.diagnose("s");
    await new Promise((resolve) => setTimeout(resolve, 50));
  });
  expect(await fact("SSH round trip")).toBe("14 ms");
  expect(await fact("Remote service round trip (host.hello)")).toBe("21 ms");
  expect(calls).toMatchObject({
    "servers.tools": 1,
    "servers.probe": 1,
    "servers.latency": 1,
    "servers.processes": 1,
    "servers.helperStatus": 1,
    "servers.daemonStatus": 1,
    "servers.projects": 1,
  });
  ui.dispose();
});

test("while the server view is open, latency and resource usage are read again every 15 seconds", async () => {
  // Only the intervals are driven by the test; everything else runs in real time.
  vi.useFakeTimers({ toFake: ["setInterval", "clearInterval"] });
  const { calls, answers, host } = stub();
  const ui = new RemoteUI(host);
  show(ui);
  expect(await fact("SSH round trip")).toBe("12 ms");
  expect(await fact("Load")).toBe("Unavailable");
  await waitFor(() => expect(calls["servers.processes"]).toBe(1));
  answers["servers.latency"] = () => ({
    connectionId: "c",
    serverId: "s",
    measuredAt: "2026-12-01T00:00:16Z",
    sshMs: 30,
    helloMs: null,
  });
  answers["servers.probe"] = () => ({ ...facts, load: "0.50 0.40 0.30" });
  await act(async () => {
    vi.advanceTimersByTime(14_999);
    await Promise.resolve();
  });
  expect(calls).toMatchObject({
    "servers.probe": 1,
    "servers.latency": 1,
    // The process list has its own, shorter interval.
    "servers.processes": 2,
  });
  await act(async () => {
    vi.advanceTimersByTime(1);
    await Promise.resolve();
  });
  await waitFor(async () => expect(await fact("SSH round trip")).toBe("30 ms"));
  expect(await fact("Load")).toBe("0.50 0.40 0.30");
  expect(calls).toMatchObject({
    "servers.probe": 2,
    "servers.latency": 2,
    // Tools are detected on demand, not on the interval.
    "servers.tools": 1,
  });
  // A closed view reads nothing more.
  cleanup();
  vi.advanceTimersByTime(60_000);
  await new Promise((resolve) => setTimeout(resolve, 20));
  expect(calls).toMatchObject({ "servers.probe": 2, "servers.latency": 2 });
  ui.dispose();
});

test("this computer's backend lists the processes it owns and stops or restarts them", async () => {
  const { asked, answers, host } = stub();
  let owned = [
    {
      pid: 4242,
      kind: "terminal",
      owner: "pty-1",
      label: "/bin/sh",
      startedAt: "2026-12-01T00:00:00Z",
      // Not Linux: memory and CPU time are not measured.
      rssKib: null,
      cpuMs: null,
    },
    {
      pid: 4343,
      kind: "agent",
      owner: "session-1",
      label: "claude-code",
      startedAt: "2026-12-01T00:00:05Z",
      rssKib: 2048,
      cpuMs: 1500,
    },
  ];
  answers["host.processes"] = () => owned;
  answers["host.processStop"] = () => {
    owned = owned.filter(({ pid }) => pid !== 4242);
    return {};
  };
  answers["host.processRestart"] = () => ({});
  const ui = new RemoteUI(host);
  show(ui, LOCAL_HOST);
  const region = within(
    await screen.findByRole("region", { name: "Local processes" }),
  );
  const terminal = within((await region.findByText("4242")).closest("tr")!);
  expect(terminal.getByText("Terminal")).toBeTruthy();
  expect(terminal.getByText("pty-1")).toBeTruthy();
  expect(terminal.getAllByText("Unavailable")).toHaveLength(2);
  // Only an agent turn can be restarted.
  expect(terminal.queryByRole("button", { name: "Restart" })).toBeNull();
  const agent = within(region.getByText("4343").closest("tr")!);
  expect(agent.getByText("Agent turn")).toBeTruthy();
  expect(agent.getByText("1.5 s")).toBeTruthy();
  fireEvent.click(agent.getByRole("button", { name: "Restart" }));
  await waitFor(() =>
    expect(asked).toContainEqual(["host.processRestart", { pid: 4343 }]),
  );
  fireEvent.click(terminal.getByRole("button", { name: "Stop" }));
  await waitFor(() => expect(region.queryByText("4242")).toBeNull());
  expect(asked).toContainEqual(["host.processStop", { pid: 4242 }]);
  expect(region.getByText("4343")).toBeTruthy();
  // The local backend is asked directly, never through a server connection.
  expect(asked.some(([method]) => method.startsWith("servers.process"))).toBe(
    false,
  );
  ui.dispose();
});
