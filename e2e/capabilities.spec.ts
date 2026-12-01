import { expect } from "@playwright/test";
import { execFile } from "node:child_process";
import { chmod, writeFile } from "node:fs/promises";
import { join, resolve } from "node:path";
import { promisify } from "node:util";
import { workspaceTest } from "./workspace-fixture";
import { wsConnection } from "../src/host/wsConnection";

// A stand-in for the Codex CLI that replays a captured stream. The native Codex
// integration has no approval prompts, no streamed text and no model list of its own.
const captured = resolve("fixtures/agent-streams/codex-stream.ndjson");
const populate = async (root: string) => {
  // The workspace is its own repository: the branch in the header is this one's, not
  // that of a repository above the fixture directory.
  await promisify(execFile)("git", [
    "-C",
    root,
    "init",
    "-b",
    "fixture-branch",
  ]);
  const fake = join(root, "codex-stand-in");
  await writeFile(
    fake,
    `#!/bin/sh
if [ "$1" = "--version" ]; then echo 'codex-cli 0.172.0 (stand-in)'; exit 0; fi
if [ "$1" = "login" ]; then echo 'Logged in using ChatGPT'; exit 0; fi
cat >/dev/null
cat '${captured.replaceAll("'", "'\"'\"'")}'
`,
  );
  await chmod(fake, 0o755);
};
const configure = async ({
  endpoint,
  token,
  root,
}: {
  endpoint: string;
  token: string;
  root: string;
}) => {
  const connection = wsConnection(endpoint, token);
  try {
    for (const [key, value] of [
      ["agents.codex.executable", join(root, "codex-stand-in")],
      ["agents.showCliIntegrations", true],
      ["agents.defaultAdapter", "codex"],
    ] as const)
      await connection.call("settings.set", { scope: "user", key, value });
  } finally {
    connection.close();
  }
};
const test = workspaceTest(populate, configure);
// The agent picker belongs to the chat layout.
const chatTest = workspaceTest(populate, configure, false, { profile: null });

test("an unsupported capability is shown as unavailable, and the session shows its lifecycle", async ({
  page,
  workspace,
}) => {
  expect(workspace).toBeTruthy();
  await page.keyboard.press("Control+Shift+A");
  const sidebar = page.getByRole("region", { name: "Agents view" });
  await sidebar.getByRole("button", { name: "New Chat", exact: true }).click();
  const panel = page.getByRole("region", { name: "Agent panel" });
  const details = panel.getByLabel("Session details");
  await expect(details).toContainText("Created");
  await expect(details).toContainText("Local");
  await expect(details).toContainText("fixture-branch");

  // The session header: every capability, with what this integration cannot do.
  await details
    .getByRole("button", { name: "Capabilities · 5 unavailable" })
    .click();
  const capabilities = details.getByLabel("Agent capabilities");
  const row = (label: string) =>
    capabilities.locator("div").filter({ hasText: label });
  for (const label of [
    "Model discovery",
    "Streaming responses",
    "Approval requests",
    "Subagents",
    "MCP support",
  ])
    await expect(row(label)).toHaveText(`${label}Unavailable`);
  await expect(row("Cancellation")).toHaveText("CancellationSupported");
  await expect(row("Session resumption")).toHaveText(
    "Session resumptionSupported",
  );
  await expect(capabilities.locator("div")).toHaveCount(15);
  await page.screenshot({ path: "tmp/shots/capabilities-header.png" });

  // After a turn the header and the session list show where the session is.
  const composer = page.getByRole("textbox", { name: "Message the agent" });
  await composer.fill("Say hello");
  await composer.press("Enter");
  await expect(details).toContainText("Completed");
  // The branch read with the session survives the turn's change events.
  await expect(details).toContainText("fixture-branch");
  await expect(
    sidebar.getByRole("button", { name: /Say hello/ }).first(),
  ).toContainText("Completed");
});

chatTest(
  "the agent picker shows what the chosen agent cannot do",
  async ({ page, workspace }) => {
    expect(workspace).toBeTruthy();
    const chat = page.getByRole("region", { name: "Chat", exact: true });
    await chat
      .getByRole("textbox", { name: "How can I help you today?" })
      .fill("A draft");
    await chat.getByRole("button", { name: /^Agent options:/ }).click();
    const picker = page.getByRole("menu", { name: "Agent options" });
    await expect(
      picker.getByText(
        "Unavailable: Model discovery, Streaming responses, Approval requests, Subagents, MCP support",
      ),
    ).toBeVisible();
    // The CLI's model names are suggestions, not a list it reported.
    await expect(picker.getByText("Suggested models")).toBeVisible();
    await expect(
      picker.getByText("This CLI does not report its models.", {
        exact: false,
      }),
    ).toBeVisible();
    await picker
      .getByRole("button", { name: /Capabilities of Codex \(CLI\)/ })
      .click();
    const capabilities = picker.getByLabel("Agent capabilities");
    await expect(
      capabilities.locator("div").filter({ hasText: "Approval requests" }),
    ).toHaveText("Approval requestsUnavailable");
    await expect(capabilities.locator("div")).toHaveCount(15);
    await page.screenshot({ path: "tmp/shots/capabilities-picker.png" });
  },
);
