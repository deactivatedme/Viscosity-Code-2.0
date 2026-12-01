import { expect, type Page } from "@playwright/test";
import { readdir, readFile } from "node:fs/promises";
import { resolve } from "node:path";
import { workspaceTest } from "./workspace-fixture";
import { wsConnection } from "../src/host/wsConnection";

// Scenario F (spec 20): an agent asks for a destructive command, the app shows it, the user
// denies or approves, and the decision is in the audit log with its actor. The agent is the
// scripted ACP stand-in; nothing is run.
const acpAgent = resolve("crates/viscosityd/tests/fixtures/acp_agent.py");
const test = workspaceTest(
  async () => {},
  async ({ endpoint, token }) => {
    const host = wsConnection(endpoint, token);
    try {
      await host.call("settings.set", {
        scope: "user",
        key: "agents.acp.custom",
        value: [
          {
            id: "fixture-acp",
            name: "Fixture ACP",
            command: "python3",
            args: [acpAgent],
          },
        ],
      });
    } finally {
      host.close();
    }
  },
);

async function ask(page: Page, text: string) {
  const panel = page.getByRole("region", { name: "Agent panel" });
  const composer = panel.getByRole("textbox", { name: "Message the agent" });
  await composer.fill(text);
  await composer.press("Enter");
  const permission = panel
    .getByRole("region", { name: "Permission required" })
    .last();
  // The request is displayed with what the agent wants to run, waiting for an answer.
  await expect(permission).toContainText("rm -rf build");
  await expect(
    permission.getByRole("button", { name: "Reject this edit" }),
  ).toBeVisible();
  return { panel, permission };
}

async function openAudit(page: Page) {
  await page.keyboard.press("Control+Shift+P");
  await page.locator("dialog[open] input").fill("Open Audit Log");
  await page.getByRole("option", { name: /Open Audit Log/ }).click();
  const audit = page.getByRole("region", { name: "Audit Log" });
  await expect(audit).toBeVisible();
  return audit;
}

test("a destructive request is shown, denied, approved and cancelled, and each decision is audited", async ({
  page,
  workspace,
}) => {
  expect(workspace).toBeTruthy();
  await page.keyboard.press("Control+Shift+A");
  const sidebar = page.getByRole("region", { name: "Agents view" });
  await expect(
    sidebar.getByRole("region", { name: "Fixture ACP" }),
  ).toContainText("Installed");
  await sidebar.getByRole("button", { name: "New Chat", exact: true }).click();
  const panel = page.getByRole("region", { name: "Agent panel" });
  await panel.getByRole("button", { name: "Adapter", exact: true }).click();
  await page.getByRole("option", { name: "Fixture ACP", exact: true }).click();

  // Deny.
  let { permission } = await ask(page, "destructive reject");
  await permission.getByRole("button", { name: "Reject this edit" }).click();
  await expect(permission).toContainText("Decision: deny");
  const audit = await openAudit(page);
  const entries = audit.getByRole("tree", { name: "Audit entries" });
  const permissions = audit.getByRole("group", { name: "Kind" });
  await permissions.getByRole("button", { name: "Permissions" }).click();
  await expect(entries.getByRole("treeitem")).toHaveCount(1);
  await expect(entries.getByRole("treeitem").first()).toContainText(
    "Agent permission · Denied · User",
  );
  await expect(entries.getByRole("treeitem").first()).toContainText(
    "Run command · rm -rf build",
  );
  await page.screenshot({ path: "tmp/shots/audit-denied.png" });

  // Approve.
  await page.keyboard.press("Control+Shift+A");
  ({ permission } = await ask(page, "destructive"));
  await permission.getByRole("button", { name: "Approve this edit" }).click();
  await expect(permission).toContainText("Decision: allow");
  await openAudit(page);
  await expect(entries.getByRole("treeitem")).toHaveCount(2);
  await expect(entries.getByRole("treeitem").first()).toContainText(
    "Agent permission · Allowed · User",
  );

  // Cancel the turn while the request is open: the host closes it.
  await page.keyboard.press("Control+Shift+A");
  ({ permission } = await ask(page, "destructive cancel"));
  await panel.getByRole("button", { name: "Stop", exact: true }).click();
  await expect(permission).toContainText(
    "Not answered: the host closed this request when its turn ended.",
  );
  await openAudit(page);
  await expect(entries.getByRole("treeitem")).toHaveCount(3);
  await expect(entries.getByRole("treeitem").first()).toContainText(
    "Agent permission · Denied · Host",
  );
  // Only the host's decision when filtered by actor.
  await audit
    .getByRole("group", { name: "Actor" })
    .getByRole("button", { name: "Host", exact: true })
    .click();
  await expect(entries.getByRole("treeitem")).toHaveCount(1);
  await entries.getByRole("treeitem").first().click();
  await expect(audit.getByLabel("Audit entry detail")).toContainText(
    '"command": "rm -rf build"',
  );
  await page.screenshot({ path: "tmp/shots/audit-host.png" });
  // Export downloads the filtered rows; nothing is written into the workspace, which a
  // Codeshare guest or an agent could read.
  const [download] = await Promise.all([
    page.waitForEvent("download"),
    audit.getByRole("button", { name: "Export…" }).click(),
  ]);
  expect(download.suggestedFilename()).toMatch(/^audit-log-.+\.json$/);
  const exported = JSON.parse(
    await readFile(await download.path(), "utf8"),
  ) as { actor: string; action: string }[];
  expect(exported.map(({ actor, action }) => [actor, action])).toEqual([
    ["host", "agent.permission"],
  ]);
  expect(
    (await readdir(workspace)).filter((name) => name.startsWith("audit-log-")),
  ).toEqual([]);

  // The conversation lists its own decisions.
  await page.keyboard.press("Control+Shift+A");
  const decisions = panel
    .getByRole("group")
    .filter({ hasText: "Decisions (3)" });
  await decisions.getByText("Decisions (3)").click();
  await expect(
    panel
      .getByRole("list", { name: "Session decisions" })
      .getByRole("listitem"),
  ).toHaveCount(3);
});
