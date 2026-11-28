import { expect } from "@playwright/test";
import { chmod, readFile, writeFile } from "node:fs/promises";
import { join } from "node:path";
import { workspaceTest } from "./workspace-fixture";
import { wsConnection } from "../src/host/wsConnection";

const test = workspaceTest(
  async (root) => {
    const file = join(root, "claude-fixture");
    await writeFile(
      file,
      `#!/bin/sh
if [ "$1" = "--version" ]; then printf '2.1.332 (timeline fixture)\\n'; exit 0; fi
if [ "$1" = "auth" ]; then printf '{"loggedIn":true,"authMethod":"fixture","subscriptionType":"test"}\\n'; exit 0; fi
cat >/dev/null
printf 'timeline contents\\n' > probe.txt
printf '%s\\n' '{"type":"system","subtype":"init","session_id":"timeline","model":"fixture"}'
printf '%s\\n' '{"type":"assistant","message":{"id":"run","content":[{"type":"tool_use","id":"tool","name":"Write","input":{"file_path":"probe.txt","content":"timeline contents"}}]}}'
printf '%s\\n' '{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"tool","content":"Wrote the file"}]},"tool_use_result":{"type":"create","filePath":"probe.txt","content":"timeline contents"}}'
printf '%s\\n' '{"type":"assistant","message":{"id":"answer","content":[{"type":"text","text":"Created probe.txt"}]}}'
printf '%s\\n' '{"type":"result","subtype":"success","is_error":false,"usage":{"input_tokens":5,"output_tokens":4}}'
`,
    );
    await chmod(file, 0o755);
  },
  async ({ endpoint, token, root }) => {
    const host = wsConnection(endpoint, token);
    try {
      await host.call("settings.set", {
        scope: "user",
        key: "agents.claude.executable",
        value: join(root, "claude-fixture"),
      });
    } finally {
      host.close();
    }
  },
);

test("projects persisted events live and opens a changed file", async ({
  page,
  workspace,
}) => {
  await page.keyboard.press("Control+Shift+G");
  await page.getByRole("button", { name: "Create Checkpoint…" }).click();
  const checkpoint = page.getByRole("dialog", { name: "Create Checkpoint" });
  await checkpoint
    .getByRole("textbox", { name: "Checkpoint name" })
    .fill("Milestone checkpoint");
  await checkpoint
    .getByRole("button", { name: "Create Checkpoint", exact: true })
    .click();
  await expect(
    page.getByText("Milestone checkpoint", { exact: true }),
  ).toBeVisible();
  await page.keyboard.press("Control+Shift+A");
  const sidebar = page.getByRole("region", { name: "Agents view" });
  await sidebar
    .getByRole("button", { name: "Agent Timeline", exact: true })
    .click();
  const timeline = page.getByRole("region", { name: "Agent Timeline" });
  const rows = timeline.getByRole("tree");
  await expect(
    rows.getByRole("treeitem", { name: /Milestone checkpoint/ }),
  ).toBeVisible();
  await expect(sidebar.getByText("Signed in · test")).toBeVisible();
  await sidebar.getByRole("button", { name: "New Chat", exact: true }).click();
  const composer = page.getByRole("textbox", { name: "Message the agent" });
  await composer.fill("Write the timeline fixture");
  await composer.press("Enter");
  await expect(
    rows.getByRole("treeitem", { name: /Write the timeline fixture/ }),
  ).toBeVisible();
  await expect(
    rows.getByRole("treeitem", { name: /probe\.txt.*Tool/ }),
  ).toBeVisible();
  const change = rows.getByRole("treeitem", {
    name: /probe\.txt.*File change/,
  });
  await expect(change).toBeVisible();
  await page.screenshot({ path: "tmp/shots/p6a-timeline.png" });
  await timeline
    .getByRole("button", { name: "File change", exact: true })
    .click();
  await expect(rows.getByRole("treeitem")).toHaveCount(1);
  const filter = timeline.getByRole("textbox", { name: "Search timeline" });
  await filter.fill("DOES NOT MATCH");
  await expect(rows.getByRole("treeitem")).toHaveCount(0);
  await filter.fill("PROBE.TXT");
  await expect(change).toBeVisible();
  await change.click();
  expect(await readFile(join(workspace, "probe.txt"), "utf8")).toBe(
    "timeline contents\n",
  );
  await expect(page.locator(".monaco-editor .view-lines")).toContainText(
    "timeline contents",
  );
});
