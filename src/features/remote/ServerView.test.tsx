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
import { DialogHost } from "../../design/primitives/Dialog";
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

// jsdom has no modal dialogs.
HTMLDialogElement.prototype.showModal = function () {
  this.setAttribute("open", "");
};
HTMLDialogElement.prototype.close = function () {
  this.removeAttribute("open");
};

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

test("a build without a bundled helper says so and points to the manual setup", async () => {
  const { answers, host } = stub();
  answers["servers.helperStatus"] = () => ({
    installed: false,
    running: false,
    path: "/home/dev/.viscosity-code/bin/viscosityd-2.0.0",
    binaryName: null,
    binarySize: null,
  });
  const ui = new RemoteUI(host);
  show(ui);
  const note = await screen.findByRole("note");
  expect(note.textContent).toBe(
    "This build of Viscosity Code bundles no helper for this server (Darwin arm64), so it cannot install one. Install viscosityd on the server by hand: Show Manual Server Setup opens the instructions and the files they use. Open Remote Workspace works from here once /home/dev/.viscosity-code/bin/viscosityd-2.0.0 exists on the server.",
  );
  expect(
    screen.getByRole<HTMLButtonElement>("button", { name: "Install Helper…" })
      .disabled,
  ).toBe(true);
  // The pointer can be followed from an installed app: the guide and both files it
  // installs are part of the build, and where the program comes from is said.
  fireEvent.click(
    screen.getByRole("button", { name: "Show Manual Server Setup" }),
  );
  const manual = within(
    await screen.findByRole("dialog", { name: "Manual server setup" }),
  );
  expect(manual.getByText(/viscosityd-linux-x64 artifact/)).toBeTruthy();
  const file = (name: string) =>
    manual.getByRole("region", { name }).querySelector("pre")?.textContent;
  expect(file("Server setup guide")).toContain("## Install by hand");
  expect(file("setup.sh")).toContain("setup.sh install [VISCOSITYD]");
  expect(file("viscosityd.service")).toContain("OOMPolicy=continue");
  fireEvent.click(manual.getByRole("button", { name: "Close" }));
  await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
  ui.dispose();
});

test("installing the helper reports how the remote service is supervised, and why not by systemd", async () => {
  const { answers, host } = stub();
  const status = {
    installed: false,
    running: false,
    path: "/home/dev/.viscosity-code/bin/viscosityd-2.0.0",
    binaryName: "viscosityd",
    binarySize: 1024,
  };
  answers["servers.helperStatus"] = () => status;
  const reason =
    "Lingering is not enabled for dev, so systemd stops a user unit when the last session of dev on the server ends.";
  let installed: object = { service: "detached", serviceNote: reason };
  answers["servers.helperInstall"] = () => ({
    status: { ...status, installed: true },
    hashVerified: true,
    ...installed,
  });
  const ui = new RemoteUI(host);
  show(ui);
  render(<DialogHost />);
  const install = async () => {
    fireEvent.click(
      await screen.findByRole("button", { name: "Install Helper…" }),
    );
    fireEvent.click(
      await screen.findByRole("button", { name: "Install Helper" }),
    );
  };
  // A build with a helper has nothing to explain about the button.
  await waitFor(() =>
    expect(
      screen.getByRole<HTMLButtonElement>("button", {
        name: "Install Helper…",
      }).disabled,
    ).toBe(false),
  );
  expect(screen.queryByRole("note")).toBeNull();
  await install();
  expect(
    await screen.findByText(
      `The remote service is not supervised by systemd: when this app starts it, it runs as a detached process. A unit that is already enabled on the server is still started by systemd at the account's next login. ${reason}`,
    ),
  ).toBeTruthy();
  // A unit installed earlier that this install could not bring up to date.
  installed = { service: "systemd", serviceNote: reason };
  await install();
  expect(
    await screen.findByText(
      `The systemd user unit viscosityd.service that was already installed on the server still starts the remote service; this install put it back as it was. ${reason}`,
    ),
  ).toBeTruthy();
  installed = { service: "systemd", serviceNote: null };
  await install();
  const enabled =
    "The systemd user unit viscosityd.service is installed and enabled: it starts the remote service the next time it is started and at boot, and restarts it after a failure.";
  expect(await screen.findByText(enabled)).toBeTruthy();
  expect(screen.queryByText(/detached process/)).toBeNull();
  // Uninstalling removes the unit, and what the install said about it with it.
  answers["servers.helperUninstall"] = () => ({
    removed: ["/home/dev/.config/systemd/user/viscosityd.service"],
  });
  answers["servers.helperStatus"] = () => status;
  fireEvent.click(
    await screen.findByRole("button", { name: "Uninstall Helper…" }),
  );
  fireEvent.click(
    await screen.findByRole("button", { name: "Uninstall Helper" }),
  );
  await waitFor(() => expect(screen.queryByText(enabled)).toBeNull());
  expect(screen.queryByText(/viscosityd\.service is installed/)).toBeNull();
  ui.dispose();
});

test("a remote service that systemd will stop at logout is said to be so before a workspace is opened", async () => {
  const { answers, host } = stub();
  const note =
    "Lingering is not enabled for dev, so systemd stops a user unit, and everything it runs, when the last session of dev on the server ends. Run `loginctl enable-linger dev` on the server (with sudo if it asks for authentication).";
  let serviceNote: string | null = note;
  answers["servers.daemonStatus"] = () => ({
    running: true,
    pid: 7,
    managedBy: "systemd",
    serviceNote,
  });
  const ui = new RemoteUI(host);
  show(ui);
  const warning = (await screen.findAllByRole("alert")).find((alert) =>
    alert.textContent.includes("will not keep running"),
  );
  expect(warning?.textContent).toBe(
    `This remote service, its agent turns and its terminals will not keep running after you disconnect. ${note}`,
  );
  cleanup();
  // With lingering there is nothing to warn about.
  serviceNote = null;
  show(ui);
  expect(
    await screen.findByText("systemd user unit viscosityd.service"),
  ).toBeTruthy();
  expect(screen.queryByText(/will not keep running/)).toBeNull();
  ui.dispose();
});
