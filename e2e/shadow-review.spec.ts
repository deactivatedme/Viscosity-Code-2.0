import { expect } from "@playwright/test";
import { chooseOption } from "./select";
import { chmod, writeFile } from "node:fs/promises";
import { join } from "node:path";
import { workspaceTest } from "./workspace-fixture";
import { wsConnection } from "../src/host/wsConnection";

const result = JSON.stringify({
  type: "item.completed",
  item: {
    id: "review-reply",
    type: "agent_message",
    text:
      "```json\n" +
      JSON.stringify({
        verdict: "request_changes",
        findings: [
          {
            severity: "major",
            file: "a.txt",
            line: 1,
            message: "Add a regression test for this change.",
          },
        ],
      }) +
      "\n```",
  },
});
const test = workspaceTest(
  async (root) => {
    await writeFile(join(root, "a.txt"), "before\n");
    const claude = join(root, "claude-fixture"),
      codex = join(root, "codex-fixture");
    await writeFile(
      claude,
      `#!/bin/sh
if [ "$1" = "--version" ]; then printf '2.1.332 (fixture)\\n'; exit 0; fi
if [ "$1" = "auth" ]; then printf '{"loggedIn":true,"authMethod":"fixture","subscriptionType":"test"}\\n'; exit 0; fi
cat >/dev/null
printf 'after\\n' > a.txt
printf '%s\\n' '{"type":"system","subtype":"init","session_id":"source"}'
printf '%s\\n' '{"type":"assistant","message":{"id":"reply","content":[{"type":"text","text":"Changed a.txt"}]}}'
printf '%s\\n' '{"type":"result","is_error":false,"usage":{"input_tokens":6,"output_tokens":4}}'
`,
    );
    await writeFile(
      codex,
      `#!/bin/sh
if [ "$1" = "--version" ]; then printf 'codex-cli fixture\\n'; exit 0; fi
if [ "$1" = "login" ]; then printf 'Logged in using ChatGPT\\n'; exit 0; fi
cat >/dev/null
printf '%s\\n' '{"type":"thread.started","thread_id":"review"}'
printf '%s\\n' '${result}'
printf '%s\\n' '{"type":"turn.completed","usage":{"input_tokens":10,"output_tokens":4}}'
`,
    );
    await Promise.all([chmod(claude, 0o755), chmod(codex, 0o755)]);
  },
  async ({ endpoint, token, root }) => {
    const host = wsConnection(endpoint, token);
    try {
      await host.call("settings.set", {
        scope: "user",
        key: "agents.claude.executable",
        value: join(root, "claude-fixture"),
      });
      await host.call("settings.set", {
        scope: "user",
        key: "agents.codex.executable",
        value: join(root, "codex-fixture"),
      });
    } finally {
      host.close();
    }
  },
);

test("reviews the recorded turn with a different adapter and prefills findings", async ({
  page,
  workspace,
}) => {
  expect(workspace).toBeTruthy();
  await page.keyboard.press("Control+Shift+A");
  const sidebar = page.getByRole("region", { name: "Agents view" });
  await expect(sidebar.getByText("Signed in · test")).toBeVisible();
  await sidebar.getByRole("button", { name: "New Chat", exact: true }).click();
  const composer = page.getByRole("textbox", { name: "Message the agent" });
  await composer.fill("Edit a.txt safely");
  await composer.press("Enter");
  await page.getByRole("button", { name: "Shadow Review…" }).click();
  const dialog = page.getByRole("dialog", { name: "Shadow Review" });
  await chooseOption(dialog.getByLabel("Reviewer"), "Codex (CLI)");
  await dialog.getByLabel("Focus note").fill("Check tests");
  await dialog.getByRole("button", { name: "Start Review" }).click();
  const review = page.getByRole("region", { name: "Shadow Review result" });
  await expect(review).toContainText("Codex (CLI) · Request changes");
  await expect(review).toContainText("Add a regression test");
  await page.screenshot({ path: "tmp/shots/p6a-shadow-review.png" });
  await review
    .getByRole("button", { name: "Send Findings to Claude Code (CLI)" })
    .click();
  await expect(composer).toHaveValue(/Add a regression test for this change/);
});
