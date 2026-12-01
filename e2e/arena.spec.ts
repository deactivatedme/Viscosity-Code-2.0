import { expect } from "@playwright/test";
import { chooseOption } from "./select";
import { execFile } from "node:child_process";
import { chmod, readFile, writeFile } from "node:fs/promises";
import { join } from "node:path";
import { promisify } from "node:util";
import { workspaceTest } from "./workspace-fixture";
import { wsConnection } from "../src/host/wsConnection";

const exec = promisify(execFile);
const test = workspaceTest(
  async (root) => {
    const git = (...args: string[]) => exec("git", ["-C", root, ...args]);
    await git("init", "-b", "main");
    await git("config", "--local", "user.name", "Arena Fixture");
    await git("config", "--local", "user.email", "arena@localhost");
    await git("config", "--local", "commit.gpgsign", "false");
    await writeFile(join(root, "README.md"), "# Arena fixture\n");
    await writeFile(join(root, "shared.txt"), "base\n");
    await writeFile(
      join(root, "arena.test.cjs"),
      "const test=require('node:test');test('fixture passes',()=>{});\n",
    );
    await git("add", "-A", "--");
    await git("commit", "-m", "Fixture");
  },
  async ({ endpoint, token, root }) => {
    const editor = join(root, ".git", "claude-fixture");
    const challenger = join(root, ".git", "codex-fixture");
    await writeFile(
      editor,
      `#!/bin/sh
if [ "$1" = "--version" ]; then printf 'Claude fixture 1\\n'; exit 0; fi
if [ "$1" = "auth" ]; then printf '{"loggedIn":true,"subscriptionType":"test"}\\n'; exit 0; fi
cat >/dev/null
printf 'first result\\n' > first.txt
printf 'Claude version\\n' > shared.txt
printf '%s\\n' '{"type":"system","subtype":"init","session_id":"claude-arena","model":"fixture-haiku"}'
printf '%s\\n' '{"type":"assistant","message":{"id":"reply","content":[{"type":"text","text":"First result ready"}]}}'
printf '%s\\n' '{"type":"result","is_error":false,"usage":{"input_tokens":12,"output_tokens":3}}'
`,
    );
    await writeFile(
      challenger,
      `#!/bin/sh
if [ "$1" = "--version" ]; then printf 'Codex fixture 1\\n'; exit 0; fi
if [ "$1" = "login" ]; then printf 'Logged in using ChatGPT\\n'; exit 0; fi
cat >/dev/null
printf 'second result\\n' > second.txt
printf 'Codex version\\n' > shared.txt
printf '%s\\n' '{"type":"thread.started","thread_id":"codex-arena"}'
printf '%s\\n' '{"type":"item.completed","item":{"id":"answer","type":"agent_message","text":"Second result ready"}}'
printf '%s\\n' '{"type":"turn.completed","usage":{"input_tokens":23,"output_tokens":6}}'
`,
    );
    await Promise.all([chmod(editor, 0o755), chmod(challenger, 0o755)]);
    const host = wsConnection(endpoint, token);
    try {
      await host.call("settings.set", {
        scope: "user",
        key: "agents.claude.executable",
        value: editor,
      });
      await host.call("settings.set", {
        scope: "user",
        key: "agents.codex.executable",
        value: challenger,
      });
    } finally {
      host.close();
    }
  },
);

test("compares isolated contestants, merges a user pick and displays recorded counts", async ({
  page,
  workspace,
}) => {
  await page.keyboard.press("Control+Shift+A");
  const agents = page.getByRole("region", { name: "Agents view" });
  await expect(agents.getByText("Signed in · test")).toBeVisible();
  await agents.getByRole("button", { name: "Compare Agents…" }).click();
  const form = page.getByRole("region", { name: "New Arena" });
  await form
    .getByLabel("Prompt", { exact: true })
    .fill("Compare two fixture changes");
  await form.getByLabel("Validation command").fill("node --test");
  await form.getByRole("button", { name: "Start Arena" }).click();
  const arena = page.getByRole("region", { name: "Arena results" });
  await expect(arena.getByText("2 of 2 passed validation")).toBeVisible({
    timeout: 20_000,
  });
  const first = arena.getByRole("article", { name: "Contestant 1" });
  const second = arena.getByRole("article", { name: "Contestant 2" });
  await expect(first).toContainText("2 files");
  await expect(second).toContainText("2 files");
  await expect(first).toContainText("Input 12");
  await expect(second).toContainText("Input 23");
  await expect(first.getByText("Exit 0", { exact: true })).toBeVisible();
  await expect(second.getByText("Exit 0", { exact: true })).toBeVisible();
  expect(await readFile(join(workspace, "shared.txt"), "utf8")).toBe("base\n");
  await page.screenshot({ path: "tmp/shots/p6a-arena.png" });
  await chooseOption(
    arena.getByLabel("File changed by multiple contestants"),
    "shared.txt",
  );
  await arena
    .getByRole("button", {
      name: "Compare Claude Code (CLI) 1 ↔ Codex (CLI) 2",
    })
    .click();
  await expect(page.locator(".monaco-diff-editor")).toContainText(
    "Claude version",
  );
  await expect(page.locator(".monaco-diff-editor")).toContainText(
    "Codex version",
  );
  await page.getByRole("tab", { name: "Arena", exact: true }).click();
  await first.getByRole("button", { name: "Pick This Result" }).click();
  await page
    .getByRole("dialog", { name: "Pick Arena Result" })
    .getByRole("button", { name: "Record Pick" })
    .click();
  await arena
    .getByRole("button", { name: "Merge Picked Result into main" })
    .click();
  await page
    .getByRole("dialog", { name: "Merge the picked result into main?" })
    .getByRole("button", { name: "Merge", exact: true })
    .click();
  await expect(page.getByText("Merged picked result into main.")).toBeVisible();
  expect(await readFile(join(workspace, "first.txt"), "utf8")).toBe(
    "first result\n",
  );
  await agents.getByRole("button", { name: "Arena Scoreboard" }).click();
  const scoreboard = page.getByRole("region", { name: "Arena Scoreboard" });
  const row = scoreboard.getByRole("row").filter({ hasText: "Claude Code" });
  await expect(row.getByRole("cell").nth(1)).toHaveText("1");
  await expect(row.getByRole("cell").nth(4)).toHaveText("1");
  await expect(scoreboard).toContainText("Picks are your choices.");
  await page.screenshot({ path: "tmp/shots/p6a-scoreboard.png" });
});
