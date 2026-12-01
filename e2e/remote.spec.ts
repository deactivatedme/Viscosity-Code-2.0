import { createHash, randomBytes } from "node:crypto";
import { chooseOption } from "./select";
import { expect } from "@playwright/test";
import type { Page, WebSocketRoute } from "@playwright/test";
import { createServer } from "node:http";
import { once } from "node:events";
import { chmod, mkdir, readFile, rm, writeFile } from "node:fs/promises";
import { dirname, join, resolve } from "node:path";
import { wsConnection } from "../src/host/wsConnection";
import { workspaceTest } from "./workspace-fixture";
import { unavailableSshFixture } from "./tools";
import { highPort, PrivateSshd } from "./sshdFixture";

const test = workspaceTest(
  async (root) => writeFile(join(root, "README.md"), "# Local workspace\n"),
  undefined,
  false,
  { flags: ["--helper-binary", resolve("target/release/viscosityd")] },
);
const missingSsh = unavailableSshFixture();
test.skip(!!missingSsh, missingSsh ?? "");

type Fixture = { port: number; username: string; key: string };
async function createProfile(
  page: Page,
  sshd: Fixture,
  name: string,
  directory?: string,
  mode?: "Session",
) {
  await page
    .getByRole("button", { name: "Remote Servers", exact: true })
    .click();
  await page
    .getByRole("region", { name: "Remote Servers" })
    .getByRole("button", { name: "Add", exact: true })
    .click();
  const form = page.getByRole("dialog", { name: "Add Server" });
  await form.getByLabel("Name", { exact: true }).fill(name);
  await form.getByLabel("Host", { exact: true }).fill("127.0.0.1");
  await form.getByLabel("Port", { exact: true }).fill(String(sshd.port));
  await form.getByLabel("Username", { exact: true }).fill(sshd.username);
  await chooseOption(form.getByLabel("Authentication"), "Private key");
  await form.getByLabel("Private key file").fill(sshd.key);
  if (directory) await form.getByLabel("Default directory").fill(directory);
  if (mode) await chooseOption(form.getByLabel("Remote service"), mode);
  await form.getByRole("button", { name: "Save Server" }).click();
  await expect(page.getByRole("heading", { name, exact: true })).toBeVisible();
}
async function trust(page: Page, fingerprint: string, screenshot?: string) {
  await page.getByRole("button", { name: "Connect", exact: true }).click();
  const dialog = page.getByRole("dialog", { name: "Unknown SSH host key" });
  await expect(dialog).toContainText(fingerprint);
  if (screenshot) await page.screenshot({ path: screenshot });
  await dialog.getByRole("button", { name: "Trust and Connect" }).click();
  await expect(page.getByRole("heading", { name: "Overview" })).toBeVisible({
    timeout: 15_000,
  });
}
async function forward(page: Page, label: string, port: number) {
  await page.getByRole("textbox", { name: "Label", exact: true }).fill(label);
  await page
    .getByRole("spinbutton", { name: "Remote port", exact: true })
    .fill(String(port));
  await page.getByRole("button", { name: "Add Forward", exact: true }).click();
  return page.getByRole("row").filter({ hasText: label });
}

test("trusts a private SSH host, uses channels and opens the helper workspace", async ({
  page,
  workspace,
}) => {
  test.setTimeout(100_000);
  const raw = process.env.P4_SSHD;
  if (!raw) throw Error("Private SSH fixture is missing");
  const sshd = JSON.parse(raw) as Fixture & {
    home: string;
    fingerprint: string;
  };
  const directory = join(sshd.home, "browser-workspace");
  await mkdir(directory);
  const file = join(directory, "remote.txt");
  await writeFile(file, "hello from the private server\n");
  const http = createServer((_req, res) =>
    res.end("from the SSH fixture"),
  ).listen(0, "127.0.0.1");
  await once(http, "listening");
  try {
    const address = http.address();
    if (!address || typeof address === "string")
      throw Error("No fixture HTTP port");
    await page.getByText("README.md", { exact: true }).dblclick();
    await expect(
      page.getByRole("tab", { name: "README.md", exact: true }),
    ).toBeVisible();
    await createProfile(page, sshd, "Private Loopback", directory);
    await trust(page, sshd.fingerprint, "tmp/shots/p4-hostkey.png");
    const { hostname, machine } = await import("node:os");
    await expect(
      page.getByText(hostname(), { exact: true }).first(),
    ).toBeVisible();
    await expect(
      page.getByText(machine(), { exact: true }).first(),
    ).toBeVisible();
    await page
      .getByRole("button", { name: "Open Remote Terminal", exact: true })
      .click();
    const remoteTerminal = page.getByRole("region", {
      name: "Remote terminal panel",
    });
    const input = remoteTerminal.getByRole("textbox", {
      name: "Terminal input",
    });
    await input.focus();
    await page.keyboard.type(
      `IFS= read -r remote_input; printf '%s' "$remote_input" | sha256sum`,
      { delay: 0 },
    );
    await page.keyboard.press("Enter");
    const payload = randomBytes(100).toString("hex");
    const expected = createHash("sha256").update(payload).digest("hex");
    await page.keyboard.type(payload, { delay: 0 });
    await page.keyboard.press("Enter");
    await expect(remoteTerminal.locator(".xterm-rows")).toContainText(expected);
    await remoteTerminal
      .getByRole("button", { name: "Close Private Loopback: shell" })
      .click();
    await expect(
      await forward(page, "Fixture HTTP", address.port),
    ).toContainText("Active");
    const unavailable = await forward(page, "Closed port", await highPort());
    await expect(unavailable).toContainText("Unreachable");
    await expect(unavailable).toContainText(
      /ConnectFailed|connect failed|channel/i,
    );
    await page.screenshot({ path: "tmp/shots/p4-server.png" });
    await page
      .getByRole("button", { name: "Install Helper…", exact: true })
      .click();
    const consent = page.getByRole("dialog", { name: "Install Helper?" });
    await expect(consent).toContainText("bytes");
    await expect(consent).toContainText(".viscosity-code/bin/viscosityd-");
    await consent
      .getByRole("button", { name: "Install Helper", exact: true })
      .click();
    const open = page.getByRole("button", {
      name: "Open Remote Workspace",
      exact: true,
    });
    await expect(open).toBeEnabled({ timeout: 35_000 });
    await open.click();
    const indicator = page.getByRole("button", { name: "⇄ Private Loopback" });
    await expect(indicator).toBeVisible({ timeout: 30_000 });
    await expect(
      page.getByRole("button", { name: "Remote Servers", exact: true }),
    ).toHaveCount(0);
    await page
      .getByRole("navigation", { name: "Views" })
      .getByRole("button", { name: "Files", exact: true })
      .click();
    await page.getByText("remote.txt", { exact: true }).dblclick();
    await expect(page.locator(".monaco-editor .view-lines")).toContainText(
      "hello from the private server",
    );
    await page.keyboard.press("Control+End");
    await page.keyboard.type("saved through SSH");
    await page.keyboard.press("Control+s");
    await expect
      .poll(() => readFile(file, "utf8"))
      .toContain("saved through SSH");
    await page.keyboard.press("Control+`");
    const helperTerminal = page.getByRole("region", { name: "Terminal panel" });
    await helperTerminal
      .getByRole("textbox", { name: "Terminal input" })
      .focus();
    await page.keyboard.type("echo helper-$((40+2))");
    await page.keyboard.press("Enter");
    await expect(helperTerminal.locator(".xterm-rows")).toContainText(
      "helper-42",
    );
    await page.screenshot({ path: "tmp/shots/p4-remote-window.png" });
    await indicator.click();
    await page
      .getByRole("menuitem", { name: "Close Remote Connection" })
      .click();
    await expect(
      page.getByRole("tab", { name: "README.md", exact: true }),
    ).toBeVisible({ timeout: 20_000 });
    await expect(indicator).toHaveCount(0);
    await expect
      .poll(() => readFile(join(workspace, "README.md"), "utf8"))
      .toBe("# Local workspace\n");
  } finally {
    http.closeAllConnections();
    await new Promise<void>((done) => http.close(() => done()));
  }
});

test("refuses a private sshd after its host key changes", async ({
  page,
  workspace,
}) => {
  const fixture = await PrivateSshd.create(join(workspace, "rotating-sshd"));
  try {
    await createProfile(page, fixture, "Rotating Host");
    const original = await fixture.fingerprint();
    await trust(page, original);
    await page.getByRole("button", { name: "Disconnect", exact: true }).click();
    await expect(
      page.getByRole("button", { name: "Connect", exact: true }),
    ).toBeVisible();
    await fixture.start(true);
    await page.getByRole("button", { name: "Connect", exact: true }).click();
    const warning = page
      .getByRole("alert")
      .filter({ hasText: "SSH host key changed" });
    await expect(warning).toContainText(original);
    await expect(warning).toContainText(await fixture.fingerprint(true));
    await expect(
      warning.getByRole("button", { name: "Forget Stored Key…" }),
    ).toBeVisible();
    await expect(page.getByRole("heading", { name: "Overview" })).toHaveCount(
      0,
    );
    await page.screenshot({ path: "tmp/shots/p4-mismatch.png" });
  } finally {
    await fixture.stop();
  }
});

test("works locally through an SSH drop, catches up with the remote turn and reports a restart", async ({
  page,
  workspace,
}) => {
  test.setTimeout(240_000);
  const fixture = await PrivateSshd.create(join(dirname(workspace), "sshd"));
  try {
    const directory = join(fixture.home, "project");
    await mkdir(directory);
    await writeFile(join(directory, "remote.txt"), "on the server\n");
    // A stand-in for the vendor CLI: it streams one message, then waits for the test to
    // release it before it writes the rest of the turn.
    const agent = join(directory, "agent-fixture");
    const release = join(directory, "release");
    const line = (value: unknown) => `'${JSON.stringify(value)}'`;
    const delta = (text: string) =>
      line({
        type: "stream_event",
        event: {
          type: "content_block_delta",
          delta: { type: "text_delta", text },
        },
      });
    const message = (id: string, text: string) =>
      line({
        type: "assistant",
        message: { id, content: [{ type: "text", text }] },
      });
    await writeFile(
      agent,
      `#!/bin/sh
if [ "$1" = "--version" ]; then printf '2.1.332 (fixture)\\n'; exit 0; fi
if [ "$1" = "auth" ]; then printf '{"loggedIn":true,"authMethod":"fixture","subscriptionType":"test"}\\n'; exit 0; fi
cat >/dev/null
printf '%s\\n' ${line({ type: "system", subtype: "init", session_id: "fixture-session" })} \\
  ${line({ type: "stream_event", event: { type: "message_start", message: { id: "m1" } } })} \\
  ${delta("streamed ")} ${delta("before the drop")} \\
  ${message("m1", "streamed before the drop")}
i=0
while [ ! -f '${release}' ] && [ "$i" -lt 3600 ]; do sleep 0.05; i=$((i+1)); done
[ -f '${release}' ] || exit 3
printf '%s\\n' ${message("m2", "continued after the drop")} ${line({ type: "result", is_error: false })}
`,
    );
    await chmod(agent, 0o755);

    await page.getByText("README.md", { exact: true }).dblclick();
    await expect(
      page.getByRole("tab", { name: "README.md", exact: true }),
    ).toBeVisible();
    // New profiles reconnect automatically and use the persistent remote service.
    await createProfile(page, fixture, "Dropping Host", directory);
    await trust(page, await fixture.fingerprint());
    await page
      .getByRole("button", { name: "Install Helper…", exact: true })
      .click();
    await page
      .getByRole("dialog", { name: "Install Helper?" })
      .getByRole("button", { name: "Install Helper", exact: true })
      .click();
    const open = page.getByRole("button", {
      name: "Open Remote Workspace",
      exact: true,
    });
    await expect(open).toBeEnabled({ timeout: 35_000 });
    await expect(page.getByText("Remote service not running")).toBeVisible();
    await open.click();
    const indicator = page.getByRole("button", { name: "⇄ Dropping Host" });
    await expect(indicator).toBeVisible({ timeout: 30_000 });

    // Point the remote service at the stand-in, the way a user's settings would.
    const data = join(fixture.home, ".viscosity-code/daemon");
    const record = JSON.parse(
      await readFile(join(data, "daemon.json"), "utf8"),
    ) as { port: number; instanceId: string };
    // The test runs on the server's machine, so it can ask the remote service directly.
    const direct = async () =>
      wsConnection(
        `ws://127.0.0.1:${record.port}/rpc`,
        (await readFile(join(data, "daemon.token"), "utf8")).trim(),
      );
    const remote = await direct();
    try {
      for (const [key, value] of [
        ["agents.claude.executable", agent],
        ["agents.codex.executable", join(directory, "missing-codex")],
        ["agents.showCliIntegrations", true],
        [
          "agents.acp.overrides",
          {
            "claude-acp": join(directory, "absent-claude-acp"),
            "codex-acp": join(directory, "absent-codex-acp"),
            "devin-acp": join(directory, "absent-devin"),
          },
        ],
      ] as const)
        await remote.call("settings.set", { scope: "user", key, value });
    } finally {
      remote.close();
    }

    // A new server starts in the default chat layout.
    const sidebar = page.getByRole("region", { name: "Agents view" });
    const composer = page.getByRole("textbox", {
      name: "How can I help you today?",
    });
    await composer.fill("Remote turn across a drop");
    await composer.press("Enter");
    const panel = page.getByRole("region", { name: "Agent panel" });
    const before = panel.getByText("streamed before the drop", { exact: true });
    const after = panel.getByText("continued after the drop", { exact: true });
    await expect(before).toHaveCount(1);
    // Selecting the session that is already shown must not repeat its streamed text.
    await sidebar
      .getByRole("button", { name: /^Remote turn across a drop/ })
      .click();
    await expect(
      panel.getByText("Remote turn across a drop").first(),
    ).toBeVisible();
    await expect(before).toHaveCount(1);
    await expect(after).toHaveCount(0);

    // The SSH connection breaks while the turn is running.
    await fixture.stop();
    const lost = page.getByRole("dialog", {
      name: "Connection to Dropping Host lost",
    });
    await expect(lost).toBeVisible({ timeout: 30_000 });
    await expect(lost.getByRole("status")).toContainText("Reconnecting");
    await expect(lost).toContainText("Last diagnostic:");
    // While the host keeps retrying, the dialog names why its last attempt failed.
    await expect(lost).toContainText("SSH connection refused", {
      timeout: 30_000,
    });
    await expect(lost).toContainText("persistent mode");
    await page.screenshot({ path: "tmp/shots/remote-connection-lost.png" });
    await lost
      .getByRole("button", { name: "Work Locally", exact: true })
      .click();

    // The local host is usable while the server is unreachable.
    await expect(
      page.getByRole("tab", { name: "README.md", exact: true }),
    ).toBeVisible({ timeout: 20_000 });
    await expect(page.locator(".monaco-editor .view-lines")).toContainText(
      "# Local workspace",
    );
    await expect(
      page.getByRole("button", { name: "⇄ Dropping Host · reconnecting" }),
    ).toBeVisible();
    await page.keyboard.press("Control+`");
    const terminal = page.getByRole("region", { name: "Terminal panel" });
    await terminal.getByRole("textbox", { name: "Terminal input" }).focus();
    await page.keyboard.type("echo local-$((40+2))");
    await page.keyboard.press("Enter");
    await expect(terminal.locator(".xterm-rows")).toContainText("local-42");

    // The turn finishes on the server while no SSH connection exists.
    await writeFile(release, "");
    const server = await direct();
    try {
      const { id } = await server.call("workspace.open", { path: directory });
      await expect
        .poll(async () => {
          const { sessions } = await server.call("agents.listSessions", {
            workspaceId: id,
          });
          return sessions.map(({ status }) => status);
        })
        .toEqual(["idle"]);
    } finally {
      server.close();
    }
    await fixture.start();
    const background = page.getByRole("button", {
      name: "⇄ Dropping Host · in background",
    });
    await expect(background).toBeVisible({ timeout: 90_000 });
    await background.click();
    await page
      .getByRole("menuitem", { name: "Return to Remote Workspace" })
      .click();
    await expect(after).toHaveCount(1, { timeout: 30_000 });
    await expect(before).toHaveCount(1);
    await expect(
      panel.getByRole("button", { name: "Stop", exact: true }),
    ).toBeHidden();
    // The same service instance answered, so nothing is reported as interrupted.
    const status = JSON.parse(
      await readFile(join(data, "daemon.json"), "utf8"),
    ) as { instanceId: string };
    expect(status.instanceId).toBe(record.instanceId);
    await expect(page.getByText(/remote service on .* restarted/)).toHaveCount(
      0,
    );

    // With the remote workspace on screen, a second drop is followed without a click.
    await fixture.stop();
    await expect(lost).toBeVisible({ timeout: 30_000 });
    await fixture.start();
    await expect(lost).toBeHidden({ timeout: 90_000 });
    await expect(indicator).toBeVisible({ timeout: 30_000 });
    await expect(after).toHaveCount(1, { timeout: 30_000 });
    await expect(before).toHaveCount(1);
    await page.screenshot({ path: "tmp/shots/remote-recovered.png" });

    // The remote service itself ends during a turn: a new instance answers the re-attach,
    // and the turn is reported as interrupted, never as finished.
    await rm(release);
    await composer.fill("Turn cut by a restart");
    await composer.press("Enter");
    await expect(before).toHaveCount(2);
    await fixture.stopDaemon();
    await expect(
      page.getByText(
        "The remote service on Dropping Host restarted while this window was disconnected. Turns that were running are shown as interrupted.",
      ),
    ).toBeVisible({ timeout: 90_000 });
    await expect(lost).toBeHidden({ timeout: 30_000 });
    await expect(
      panel.getByText("The host stopped while this turn was running."),
    ).toBeVisible({ timeout: 30_000 });
    await expect(
      sidebar.getByRole("button", { name: /^Remote turn across a drop/ }),
    ).toHaveAccessibleName(/interrupted/);
    await expect(
      panel.getByRole("button", { name: "Stop", exact: true }),
    ).toBeHidden();
    await expect(after).toHaveCount(1);
    await page.screenshot({ path: "tmp/shots/remote-restarted.png" });

    // The server view reports the running service and stops it on request. The workspace
    // kept in the background is closed first, so nothing re-attaches and restarts it.
    await indicator.click();
    await page
      .getByRole("menuitem", { name: "Work Locally (Keep Remote Workspace)" })
      .click();
    await expect(background).toBeVisible({ timeout: 20_000 });
    await page.keyboard.press("Control+Shift+P");
    const palette = page.getByRole("combobox", { name: "Type a command" });
    await palette.fill("Show Remote Servers");
    await palette.press("Enter");
    await page
      .getByRole("region", { name: "Remote Servers" })
      .getByRole("button", { name: /Dropping Host/ })
      .click();
    const service = page.getByLabel("Remote service", { exact: true });
    const running = JSON.parse(
      await readFile(join(data, "daemon.json"), "utf8"),
    ) as { pid: number; instanceId: string };
    expect(running.instanceId).not.toBe(record.instanceId);
    await expect(service).toContainText("Running");
    await expect(service).toContainText(String(running.pid));
    await expect(service).toContainText(running.instanceId);
    await expect(service).toContainText("Nothing (detached process)");
    await page.screenshot({ path: "tmp/shots/remote-service-state.png" });
    // The profile is switched to session mode while its persistent service still runs:
    // the view keeps reporting that service and still offers to stop it.
    await page.getByRole("button", { name: "Edit", exact: true }).click();
    const edit = page.getByRole("dialog", { name: "Edit Server" });
    await chooseOption(edit.getByLabel("Remote service"), "Session");
    await edit.getByRole("button", { name: "Save Server" }).click();
    await expect(edit).toBeHidden();
    await expect(
      page.getByText(
        /A persistent remote service from an earlier connection is still running/,
      ),
    ).toBeVisible();
    await expect(service).toContainText(String(running.pid));
    await page.screenshot({ path: "tmp/shots/remote-service-other-mode.png" });
    await page
      .getByRole("button", { name: "Stop Remote Service…", exact: true })
      .click();
    const confirmStop = page.getByRole("dialog", {
      name: "Stop the remote service?",
    });
    await expect(confirmStop).toContainText("closed first");
    await confirmStop
      .getByRole("button", { name: "Stop Remote Service", exact: true })
      .click();
    // It ended when asked: no kill was needed.
    await expect(page.getByText("Remote service stopped.")).toBeVisible({
      timeout: 30_000,
    });
    // Session mode has no service between connections, so nothing is left to stop.
    await expect(service).toHaveCount(0);
    await expect(
      page.getByRole("button", { name: "Stop Remote Service…", exact: true }),
    ).toHaveCount(0);
    await expect(background).toHaveCount(0);
    // The process the view named is gone and no other one took its place.
    await expect
      .poll(() => {
        try {
          return process.kill(running.pid, 0);
        } catch {
          return false;
        }
      })
      .toBe(false);
    await expect
      .poll(() =>
        readFile(join(data, "daemon.json"), "utf8").catch(() => "removed"),
      )
      .toBe("removed");
  } finally {
    await fixture.stopDaemon();
    await fixture.stop();
  }
});

test("session mode: keeps the remote workspace across a redial of the window's host and shows a host that gave up as stopped", async ({
  page,
  workspace,
}) => {
  test.setTimeout(240_000);
  const fixture = await PrivateSshd.create(join(dirname(workspace), "sshd"));
  // The page reaches its hosts through this route, so the test can cut the socket to
  // its own host alone: that is the first one the page opens.
  let own: string | undefined;
  let refuse = false;
  const sockets: WebSocketRoute[] = [];
  await page.routeWebSocket(/\/rpc$/, (socket) => {
    own ??= socket.url();
    if (socket.url() === own) {
      if (refuse) return void socket.close();
      sockets.push(socket);
    }
    socket.connectToServer();
  });
  await page.reload();
  try {
    const directory = join(fixture.home, "project");
    await mkdir(directory);
    await writeFile(join(directory, "remote.txt"), "on the server\n");
    await expect(page.getByText("README.md", { exact: true })).toBeVisible();
    await createProfile(page, fixture, "Session Host", directory, "Session");
    await trust(page, await fixture.fingerprint());
    await page
      .getByRole("button", { name: "Install Helper…", exact: true })
      .click();
    const consent = page.getByRole("dialog", { name: "Install Helper?" });
    await expect(consent).toContainText("stops when the SSH connection closes");
    await consent
      .getByRole("button", { name: "Install Helper", exact: true })
      .click();
    const open = page.getByRole("button", {
      name: "Open Remote Workspace",
      exact: true,
    });
    await expect(open).toBeEnabled({ timeout: 35_000 });
    // No persistent service exists on this server, so none is reported or offered.
    await expect(
      page.getByText(/^Session: the remote service runs only/),
    ).toBeVisible();
    await expect(
      page.getByLabel("Remote service", { exact: true }),
    ).toHaveCount(0);
    await expect(
      page.getByRole("button", { name: "Stop Remote Service…", exact: true }),
    ).toHaveCount(0);
    await open.click();
    const indicator = page.getByRole("button", { name: "⇄ Session Host" });
    await expect(indicator).toBeVisible({ timeout: 30_000 });
    const files = page
      .getByRole("navigation", { name: "Views" })
      .getByRole("button", { name: "Files", exact: true });
    await files.click();
    await expect(page.getByText("remote.txt", { exact: true })).toBeVisible();

    // The window's own host connection closes while the remote workspace is on screen.
    refuse = true;
    await Promise.all(sockets.splice(0).map((socket) => socket.close()));
    await expect(
      page.getByRole("heading", { name: "Host connection lost" }),
    ).toBeVisible();
    refuse = false;
    // The same host still holds the SSH connection: the workspace is attached again
    // and the window says where it went.
    await expect(
      page.getByText(
        "The host connection is back. The remote workspace on Session Host is being re-attached in the background.",
      ),
    ).toBeVisible({ timeout: 40_000 });
    const background = page.getByRole("button", {
      name: "⇄ Session Host · in background",
    });
    await expect(background).toBeVisible({ timeout: 40_000 });
    await background.click();
    await page
      .getByRole("menuitem", { name: "Return to Remote Workspace" })
      .click();
    await expect(indicator).toBeVisible({ timeout: 30_000 });
    await files.click();
    await expect(page.getByText("remote.txt", { exact: true })).toBeVisible({
      timeout: 20_000,
    });

    // The SSH connection drops: the dialog says what this mode means and why the host's
    // attempts fail.
    await fixture.stop();
    const lost = page.getByRole("dialog", {
      name: "Connection to Session Host lost",
    });
    await expect(lost).toBeVisible({ timeout: 30_000 });
    await expect(lost).toContainText("session mode");
    await expect(lost).toContainText("SSH connection refused", {
      timeout: 30_000,
    });
    // The server answers again with another host key. The host stops trying, and the
    // dialog reports that instead of a retry that cannot succeed.
    await fixture.start(true);
    await expect(lost.getByRole("status")).toHaveText(
      "Automatic reconnection stopped.",
      { timeout: 90_000 },
    );
    await expect(lost).toContainText("SSH host key changed");
    await page.screenshot({ path: "tmp/shots/remote-reconnect-stopped.png" });
    await lost
      .getByRole("button", { name: "Work Locally", exact: true })
      .click();
    const closed = page.getByRole("button", {
      name: "⇄ Session Host · disconnected",
    });
    await expect(closed).toBeVisible({ timeout: 20_000 });
    await expect(page.getByText("README.md", { exact: true })).toBeVisible();
    await closed.click();
    await page
      .getByRole("menuitem", { name: "Close Remote Connection" })
      .click();
    await expect(closed).toHaveCount(0);
  } finally {
    await fixture.stop();
  }
});
