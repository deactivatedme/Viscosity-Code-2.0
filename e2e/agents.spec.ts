import { expect } from "@playwright/test";
import { readFile, readdir, writeFile, chmod } from "node:fs/promises";
import { join, resolve } from "node:path";
import { workspaceTest } from "./workspace-fixture";
import { wsConnection } from "../src/host/wsConnection";

const captured = resolve("fixtures/agent-streams/claude-multi.ndjson");
const capturedPath = captured.replaceAll("'", "'\"'\"'");
const test = workspaceTest(
  async (root) => {
    const fake = join(root, "claude-fixture");
    await writeFile(
      fake,
      `#!/bin/sh
if [ "$1" = "--version" ]; then printf '2.1.332 (fixture)\\n'; exit 0; fi
if [ "$1" = "auth" ]; then printf '{"loggedIn":true,"authMethod":"fixture","subscriptionType":"test"}\\n'; exit 0; fi
: > argv.txt
skip=0
resume=0
for arg in "$@"; do
  [ "$arg" != --resume ] || resume=1
  if [ "$skip" = 1 ]; then printf '%s\\n' '[bridge token omitted]' >> argv.txt; skip=0
  else printf '%s\\n' "$arg" >> argv.txt; [ "$arg" != --mcp-config ] || skip=1
  fi
done
cat >/dev/null
printf hi > probe.txt
if [ "$resume" = 1 ]; then
  tail -n +12 '${capturedPath}'
else
  head -n 11 '${capturedPath}'
fi | while IFS= read -r line; do printf '%s\\n' "$line"; sleep 0.035; done
`,
    );
    await chmod(fake, 0o755);
  },
  async ({ endpoint, token, root }) => {
    const connection = wsConnection(endpoint, token);
    try {
      await connection.call("settings.set", {
        scope: "user",
        key: "agents.claude.executable",
        value: join(root, "claude-fixture"),
      });
      await connection.call("settings.set", {
        scope: "user",
        key: "agents.codex.executable",
        value: join(root, "missing-codex"),
      });
    } finally {
      connection.close();
    }
  },
);

test("streams a captured turn, restores it, renames, exports, searches and deletes", async ({
  page,
  workspace,
}) => {
  await page.keyboard.press("Control+Shift+A");
  const sidebar = page.getByRole("region", { name: "Agents view" });
  await expect(sidebar.getByText("Signed in · test")).toBeVisible();
  await page.screenshot({ path: "tmp/shots/p2a-agents-sidebar.png" });
  await sidebar.getByRole("button", { name: "New Chat", exact: true }).click();
  const composer = page.getByRole("textbox", { name: "Message the agent" });
  await composer.fill("Hermetic conversation prompt");
  await composer.press("Enter");
  const panel = page.getByRole("region", { name: "Agent panel" });
  await expect(
    panel.getByText("I created", { exact: false }).first(),
  ).toBeVisible();
  const write = panel
    .locator("details")
    .filter({ has: page.locator("summary", { hasText: "Write" }) })
    .first();
  await write.locator("summary").click();
  await expect(write.getByText("/workspace/probe.txt · create")).toBeVisible();
  await expect(panel.getByText(/in 4 · out 335/)).toBeVisible();
  await expect(
    panel.getByText(/seven_day limit: allowed/).first(),
  ).toBeAttached();
  await expect(composer).toBeEditable();
  await composer.fill("Hermetic follow-up");
  await composer.press("Enter");
  await expect(panel.getByText("second-turn-ok")).toBeVisible();

  await page.getByRole("button", { name: "Explorer", exact: true }).click();
  await page.getByRole("treeitem", { name: "probe.txt", exact: true }).click();
  await expect(page.locator(".monaco-editor .view-lines")).toContainText("hi");
  await page.getByRole("button", { name: "Explorer", exact: true }).click();
  await page.screenshot({
    path: "tmp/shots/p2a-agents-captured-conversation.png",
  });

  await page.reload();
  await expect(panel.getByText("Hermetic conversation prompt")).toBeVisible();
  await page
    .getByRole("navigation", { name: "Activity" })
    .getByRole("button", { name: "Agents", exact: true })
    .click();
  const session = sidebar.getByRole("button", {
    name: /Hermetic conversation prompt/,
  });
  await session.click({ button: "right" });
  await page.getByRole("menuitem", { name: "Rename" }).click();
  const rename = sidebar.getByRole("textbox", { name: "Rename session" });
  await rename.fill("Renamed fixture");
  await rename.press("Enter");
  const renamed = sidebar.getByRole("button", { name: /Renamed fixture/ });
  await expect(renamed).toBeVisible();
  await renamed.click({ button: "right" });
  await page.getByRole("menuitem", { name: "Export as Markdown" }).click();
  await expect(
    page.getByRole("tab", { name: /^agent-session-.*\.md$/ }),
  ).toBeVisible();
  const name = (await readdir(workspace)).find((name) =>
    /^agent-session-.*\.md$/.test(name),
  );
  expect(name).toBeTruthy();
  expect(await readFile(join(workspace, name!), "utf8")).toContain(
    "Hermetic conversation prompt",
  );
  await sidebar
    .getByRole("textbox", { name: "Search sessions" })
    .fill("Hermetic conversation");
  await expect(renamed).toBeVisible();
  await renamed.click({ button: "right" });
  await page.getByRole("menuitem", { name: "Delete" }).click();
  await page
    .getByRole("dialog")
    .getByRole("button", { name: "Delete", exact: true })
    .click();
  await expect(renamed).toHaveCount(0);
});

test("Femboy voice and persona are applied to a new chat", async ({
  page,
  workspace,
}) => {
  await page.keyboard.press("Control+Comma");
  await page.getByRole("switch", { name: "Femboy Mode ♡" }).click();
  await expect(
    page.getByRole("switch", { name: "Femboy Mode ♡" }),
  ).toHaveAttribute("aria-checked", "true");
  await page
    .getByRole("navigation", { name: "Activity" })
    .getByRole("button", { name: "Agents", exact: true })
    .click();
  const sidebar = page.getByRole("region", { name: "Agents view" });
  await sidebar.getByRole("button", { name: "New Chat~ ♡" }).click();
  const composer = page.getByRole("textbox", {
    name: "Ask me anything, nya~ ♡",
  });
  await composer.fill("Use the selected style");
  await composer.press("Enter");
  await expect(
    page.getByRole("article", { name: "Assistant message" }),
  ).toContainText("I created");
  const argv = await readFile(join(workspace, "argv.txt"), "utf8");
  expect(argv).toContain(
    "--append-system-prompt\nThe following is a style preference",
  );
  expect(argv).toContain("Extra-Cute Femboy Persona");
  await page.screenshot({ path: "tmp/shots/p2a-agents-femboy.png" });
});

test("a missing executable is reported and sending is blocked inline", async ({
  page,
  workspace,
}) => {
  await page.keyboard.press("Control+Comma");
  const settings = page.getByRole("navigation", {
    name: "Settings categories",
  });
  await settings.getByRole("button", { name: "Agents", exact: true }).click();
  const executable = page.getByRole("textbox", {
    name: "Claude Code Executable",
  });
  await executable.fill(join(workspace, "not-installed"));
  await executable.press("Enter");
  await page
    .getByRole("navigation", { name: "Activity" })
    .getByRole("button", { name: "Agents", exact: true })
    .click();
  const sidebar = page.getByRole("region", { name: "Agents view" });
  await sidebar.getByRole("button", { name: "Refresh adapters" }).click();
  await expect(
    sidebar.getByRole("region", { name: "Claude Code (CLI)" }),
  ).toContainText("Not installed");
  await sidebar.getByRole("button", { name: "New Chat", exact: true }).click();
  const panel = page.getByRole("region", { name: "Agent panel" });
  const adapter = panel.getByRole("button", { name: "Adapter", exact: true });
  await adapter.click();
  await page
    .getByRole("option", { name: "Claude Code (CLI)", exact: true })
    .click();
  await expect(adapter).toHaveText("Claude Code (CLI)");
  const composer = page.getByRole("textbox", { name: "Message the agent" });
  await composer.fill("Can you run?");
  await composer.press("Enter");
  await expect(
    page.getByRole("alert").getByText("This adapter is not installed."),
  ).toBeVisible();
});

test("a custom ACP agent streams a plan and tool diff with vendor permission options", async ({
  page,
  workspace,
}) => {
  await page.keyboard.press("Control+Comma");
  await page
    .getByRole("navigation", { name: "Settings categories" })
    .getByRole("button", { name: "Agents", exact: true })
    .click();
  const custom = page.getByRole("region", { name: "Custom ACP Agents" });
  await custom.getByRole("button", { name: "Add ACP agent" }).click();
  await custom.getByLabel("ID", { exact: true }).fill("fixture-acp");
  await custom.getByLabel("Name", { exact: true }).fill("Fixture ACP");
  await custom.getByLabel("Command", { exact: true }).fill("python3");
  await custom
    .getByLabel("Arguments (JSON array)", { exact: true })
    .fill(
      JSON.stringify([
        resolve("crates/viscosityd/tests/fixtures/acp_agent.py"),
      ]),
    );
  await custom.getByRole("button", { name: "Save ACP agent" }).click();
  await expect(
    custom.getByRole("button", { name: "Edit Fixture ACP" }),
  ).toBeVisible();

  await writeFile(join(workspace, "sample.txt"), "before\n");
  await page.keyboard.press("Control+Shift+A");
  const sidebar = page.getByRole("region", { name: "Agents view" });
  await expect(
    sidebar.getByRole("region", { name: "Fixture ACP" }),
  ).toContainText("Installed");
  await sidebar.getByRole("button", { name: "New Chat", exact: true }).click();
  const panel = page.getByRole("region", { name: "Agent panel" });
  const adapter = panel.getByRole("button", { name: "Adapter", exact: true });
  await adapter.click();
  await page.getByRole("option", { name: "Fixture ACP", exact: true }).click();
  await expect(panel.getByPlaceholder("Agent default")).toBeDisabled();
  const composer = panel.getByRole("textbox", { name: "Message the agent" });
  await composer.fill("Update the fixture");
  await composer.press("Enter");
  await expect(panel.getByText("ACP streamed text")).toBeVisible();
  const plan = panel.getByRole("list", { name: "Agent plan" });
  await expect(plan).toContainText("◐Update the fixture");
  const permission = panel.getByRole("region", { name: "Permission required" });
  await expect(
    permission.getByRole("button", { name: "Trust these edits" }),
  ).toBeVisible();
  await page.screenshot({ path: "tmp/shots/p2b-acp-conversation.png" });
  await permission.getByRole("button", { name: "Approve this edit" }).click();
  await expect(plan).toContainText("●Update the fixture");
  await expect(
    panel.getByText("Usage unavailable for this agent"),
  ).toBeVisible();
  await panel.getByText("Edit fixture", { exact: true }).click();
  const patch = panel.getByLabel("File patch");
  await expect(patch).toContainText("-before");
  await expect(patch).toContainText("+after");
  await expect(
    panel.getByRole("button", { name: "Model", exact: true }),
  ).toHaveText("Model A");
});
