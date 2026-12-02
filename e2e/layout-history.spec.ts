import { expect, type Page } from "@playwright/test";
import { chmod, writeFile } from "node:fs/promises";
import { join } from "node:path";
import { workspaceTest } from "./workspace-fixture";
import { wsConnection } from "../src/host/wsConnection";

/** A Claude CLI stand-in whose turn streams 1500 separate answers. */
const test = workspaceTest(
  async (root) => {
    const fake = join(root, "claude-fixture");
    await writeFile(
      fake,
      `#!/bin/sh
if [ "$1" = "--version" ]; then printf '2.1.332 (fixture)\\n'; exit 0; fi
if [ "$1" = "auth" ]; then printf '{"loggedIn":true,"authMethod":"fixture","subscriptionType":"test"}\\n'; exit 0; fi
cat >/dev/null
printf '%s\\n' '{"type":"system","subtype":"init","session_id":"history-session"}'
i=0
while [ "$i" -lt 1500 ]; do
  printf '{"type":"assistant","message":{"id":"m%d","content":[{"type":"text","text":"history line %d"}]}}\\n' "$i" "$i"
  i=$((i+1))
done
printf '%s\\n' '{"type":"result","is_error":false}'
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
    } finally {
      connection.close();
    }
  },
);

async function palette(page: Page, title: string) {
  await page.keyboard.press("Control+Shift+P");
  await page.locator("dialog[open] input").fill(title);
  await page.getByRole("option", { name: title }).first().click();
}

test("scrolling back through a long conversation loads earlier pages", async ({
  page,
  workspace,
}) => {
  test.setTimeout(120_000);
  expect(workspace).toBeTruthy();
  await page.keyboard.press("Control+Shift+A");
  const sidebar = page.getByRole("region", { name: "Agents view" });
  await sidebar.getByRole("button", { name: "New Chat", exact: true }).click();
  const composer = page.getByRole("textbox", { name: "Message the agent" });
  await composer.fill("The oldest prompt of this history");
  await composer.press("Enter");
  const panel = page.getByRole("region", { name: "Agent panel" });
  await expect(panel.getByText("history line 1499")).toBeVisible({
    timeout: 60_000,
  });
  await expect(composer).toBeEditable();
  // A fresh view reads only the newest page of the stored events.
  await page.reload();
  const conversation = panel.getByRole("region", { name: "Conversation" });
  await expect(conversation.getByText("history line 1499")).toBeVisible();
  const oldest = conversation.getByText("The oldest prompt of this history");
  await expect(oldest).toHaveCount(0);
  // Scrolling to the top loads the page before it, until the first prompt arrives.
  await expect(async () => {
    await conversation.evaluate((node) => {
      node.scrollTop = 0;
      node.dispatchEvent(new Event("scroll"));
    });
    await expect(oldest).toBeVisible({ timeout: 1_000 });
  }).toPass({ timeout: 30_000 });
  await expect(
    conversation.getByText("history line 0", { exact: true }),
  ).toBeAttached();
  // The session list is rendered through the virtual list.
  await page
    .getByRole("navigation", { name: "Activity" })
    .getByRole("button", { name: "Agents", exact: true })
    .click();
  await expect(sidebar.getByRole("tree", { name: "Sessions" })).toBeVisible();
});

test("rail destinations, saved layouts and the test results tab", async ({
  page,
  workspace,
}) => {
  test.setTimeout(90_000);
  expect(workspace).toBeTruthy();
  const rail = page.getByRole("navigation", { name: "Activity" });
  // Settings, Workflows and Projects are first-level destinations of the rail.
  await rail.getByRole("button", { name: "Settings", exact: true }).click();
  await expect(
    page.getByRole("tab", { name: "Settings", exact: true }),
  ).toBeVisible();
  await rail.getByRole("button", { name: "Workflows", exact: true }).click();
  await expect(page.getByRole("region", { name: "Workflows" })).toBeVisible();
  await rail.getByRole("button", { name: "Projects", exact: true }).click();
  await expect(page.locator("dialog[open] input")).toHaveAttribute(
    "placeholder",
    "Switch workspace",
  );
  await page.keyboard.press("Escape");

  // A named layout keeps the sidebar view and the bottom panel.
  await rail.getByRole("button", { name: "Search", exact: true }).click();
  await expect(
    page.getByRole("complementary", { name: "Search" }),
  ).toBeVisible();
  await palette(page, "Toggle Terminal");
  await page
    .getByRole("tablist", { name: "Bottom panel" })
    .getByRole("tab", { name: "Test results" })
    .click();
  const tests = page.getByRole("region", { name: "Test results panel" });
  await expect(
    tests.getByText("No validation results recorded for the agents shown."),
  ).toBeVisible();
  await palette(page, "Save Layout…");
  await page.locator("dialog[open] input").fill("Review");
  await page.getByRole("option", { name: "Save as “Review”" }).click();
  await expect(page.getByText("Saved layout “Review”.")).toBeVisible();
  await tests.getByRole("button", { name: "Close Panel" }).click();
  await expect(tests).toBeHidden();
  await rail.getByRole("button", { name: "Explorer", exact: true }).click();
  await expect(
    page.getByRole("complementary", { name: "Explorer" }),
  ).toBeVisible();

  // Restored after a reload, from the workspace state.
  await page.waitForTimeout(800);
  await page.reload();
  await expect(
    page.getByRole("complementary", { name: "Explorer" }),
  ).toBeVisible();
  await palette(page, "Apply Saved Layout…");
  await page.getByRole("option", { name: "Review" }).click();
  await expect(
    page.getByRole("complementary", { name: "Search" }),
  ).toBeVisible();
  await expect(tests).toBeVisible();

  await palette(page, "Delete Saved Layout…");
  await page.getByRole("option", { name: "Review" }).click();
  await expect(page.getByText("Deleted layout “Review”.")).toBeVisible();
  await page.keyboard.press("Control+Shift+P");
  await page.locator("dialog[open] input").fill("Apply Saved Layout");
  await expect(
    page.getByRole("option", { name: /Apply Saved Layout/ }),
  ).toHaveCount(0);
  await page.keyboard.press("Escape");
});
