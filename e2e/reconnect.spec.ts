import { expect } from "@playwright/test";
import type { WebSocketRoute } from "@playwright/test";
import { readFile, writeFile } from "node:fs/promises";
import { join } from "node:path";
import { workspaceTest } from "./workspace-fixture";

const test = workspaceTest((root) =>
  writeFile(join(root, "README.md"), "# Reconnect\n"),
);

test("redials a local WebSocket host that closed and shows the state meanwhile", async ({
  page,
  workspace,
}) => {
  // The page reaches its host through this route, so the test can cut the socket and
  // refuse new ones while the daemon itself keeps running.
  let refuse = false;
  const sockets: WebSocketRoute[] = [];
  await page.routeWebSocket(/\/rpc$/, (socket) => {
    if (refuse) return void socket.close();
    socket.connectToServer();
    sockets.push(socket);
  });
  await page.reload();
  await page.getByText("README.md", { exact: true }).dblclick();
  const editor = page.locator(".monaco-editor .view-lines");
  await expect(editor).toContainText("# Reconnect");
  await page.keyboard.press("Control+End");
  await page.keyboard.type("unsaved through the drop");
  await expect(editor).toContainText("unsaved through the drop");

  refuse = true;
  await Promise.all(sockets.map((socket) => socket.close()));
  await expect(
    page.getByRole("heading", { name: "Host connection lost" }),
  ).toBeVisible();
  await expect(page.getByText(/Reconnecting/)).toBeVisible();
  await expect(
    page.getByText(/Last diagnostic: Host connection closed/),
  ).toBeVisible();
  // Refused attempts are retried rather than ending in a dead window.
  await expect(page.getByText(/attempt [2-9]/i)).toBeVisible({
    timeout: 15_000,
  });
  await page.screenshot({ path: "tmp/shots/local-host-lost.png" });

  refuse = false;
  await expect(page.getByRole("tree")).toBeVisible({ timeout: 40_000 });
  // The same host answered: the unsaved buffer is back and nothing claims a restart.
  await expect(editor).toContainText("unsaved through the drop");
  await expect(page.getByText(/host restarted/i)).toHaveCount(0);
  await page.keyboard.press("Control+s");
  await expect
    .poll(() => readFile(join(workspace, "README.md"), "utf8"))
    .toContain("unsaved through the drop");
});
