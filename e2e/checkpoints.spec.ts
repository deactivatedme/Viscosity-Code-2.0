import { expect } from "@playwright/test";
import { chmod, readFile, rm, writeFile } from "node:fs/promises";
import { join } from "node:path";
import { workspaceTest } from "./workspace-fixture";
import { wsConnection } from "../src/host/wsConnection";

const test = workspaceTest(
  async (root) => {
    await writeFile(join(root, "a.txt"), "original a\n");
    await writeFile(join(root, "deleted.txt"), "original deleted\n");
    const file = join(root, "claude-fixture");
    await writeFile(
      file,
      `#!/bin/sh
if [ "$1" = "--version" ]; then printf '2.1.332 (fixture)\\n'; exit 0; fi
if [ "$1" = "auth" ]; then printf '{"loggedIn":true,"authMethod":"fixture","subscriptionType":"test"}\\n'; exit 0; fi
cat >/dev/null
printf 'agent change\\n' > a.txt
printf '%s\\n' '{"type":"system","subtype":"init","session_id":"checkpoint-fixture","model":"fixture"}'
printf '%s\\n' '{"type":"assistant","message":{"id":"turn","content":[{"type":"text","text":"Checkpoint fixture changed a.txt"}]}}'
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

test("compares and selectively restores files while respecting dirty buffers", async ({
  page,
  workspace,
}) => {
  await page.keyboard.press("Control+Shift+G");
  const list = page.getByRole("region", { name: "Checkpoints", exact: true });
  await list.getByRole("button", { name: "Create Checkpoint…" }).click();
  const create = page.getByRole("dialog", { name: "Create Checkpoint" });
  await create
    .getByRole("textbox", { name: "Checkpoint name" })
    .fill("Before changes");
  await create
    .getByRole("button", { name: "Create Checkpoint", exact: true })
    .click();
  const named = list.getByRole("article").filter({ hasText: "Before changes" });
  await expect(named).toBeVisible();
  await writeFile(join(workspace, "a.txt"), "modified a\n");
  await writeFile(join(workspace, "new.txt"), "new file\n");
  await rm(join(workspace, "deleted.txt"));
  await named
    .getByRole("button", { name: "Compare with Working Tree" })
    .click();
  const diff = page.getByRole("region", { name: "Checkpoint changes" });
  for (const name of ["a.txt", "deleted.txt", "new.txt"])
    await expect(
      diff.getByRole("button", { name: new RegExp(name.replace(".", "\\.")) }),
    ).toBeVisible();
  await diff.getByRole("button", { name: /a\.txt/ }).click();
  await expect(page.locator(".monaco-diff-editor")).toBeVisible();
  await page.screenshot({ path: "tmp/shots/p6a-checkpoints.png" });
  await named.getByRole("button", { name: "Restore…" }).click();
  const dialog = page.getByRole("dialog", { name: "Restore Checkpoint" });
  await dialog.getByRole("checkbox", { name: /deleted\.txt/ }).uncheck();
  await dialog.getByRole("checkbox", { name: /new\.txt/ }).uncheck();
  await dialog.getByRole("button", { name: "Restore Selected" }).click();
  await expect
    .poll(() => readFile(join(workspace, "a.txt"), "utf8"))
    .toBe("original a\n");
  expect(await readFile(join(workspace, "new.txt"), "utf8")).toBe("new file\n");
  await page.getByRole("button", { name: "Explorer", exact: true }).click();
  await page.getByText("a.txt", { exact: true }).dblclick();
  const editor = page.locator(".monaco-editor .view-lines");
  await expect(editor).toContainText("original a");
  await editor.click();
  await page.keyboard.press("Control+End");
  await page.keyboard.type("disk dirty");
  await expect(editor).toContainText("disk dirty");
  await page.keyboard.press("Control+s");
  await expect
    .poll(() => readFile(join(workspace, "a.txt"), "utf8"))
    .toContain("disk dirty");
  await page.keyboard.type("buffer dirty");
  await expect(editor).toContainText("buffer dirty");
  await page.keyboard.press("Control+Shift+G");
  await named.getByRole("button", { name: "Restore…" }).click();
  await expect(dialog.getByRole("alert")).toContainText("unsaved buffers");
  await expect(
    dialog.getByRole("button", { name: "Restore All" }),
  ).toBeDisabled();
  await dialog.getByRole("button", { name: "Cancel" }).click();
  await page.locator(".monaco-editor .view-lines").click();
  await page.keyboard.press("Control+s");
  await expect
    .poll(() => readFile(join(workspace, "a.txt"), "utf8"))
    .toContain("buffer dirty");
  await named.getByRole("button", { name: "Restore…" }).click();
  await dialog.getByRole("button", { name: "Restore All" }).click();
  const toast = page.getByText(/Restored 2 · moved to Trash/);
  await expect(toast).toBeVisible();
  expect(await readFile(join(workspace, "deleted.txt"), "utf8")).toBe(
    "original deleted\n",
  );
  expect(await readFile(join(workspace, "a.txt"), "utf8")).toBe("original a\n");
  const removal = (await toast.textContent())?.includes("not removed")
    ? "notRemoved"
    : "system trash";
  console.log(`checkpoint e2e removal: ${removal}`);
});

test("restores the automatic checkpoint linked to an editing turn", async ({
  page,
  workspace,
}) => {
  await page.keyboard.press("Control+Shift+A");
  const sidebar = page.getByRole("region", { name: "Agents view" });
  await expect(sidebar.getByText("Signed in · test")).toBeVisible();
  await sidebar.getByRole("button", { name: "New Chat", exact: true }).click();
  const composer = page.getByRole("textbox", { name: "Message the agent" });
  await composer.fill("Change a.txt");
  await composer.press("Enter");
  await expect
    .poll(() => readFile(join(workspace, "a.txt"), "utf8"))
    .toBe("agent change\n");
  const conversation = page.getByRole("region", { name: "Conversation" });
  await conversation
    .getByRole("button", { name: "Restore to before this message…" })
    .click();
  await page
    .getByRole("dialog", { name: "Restore Checkpoint" })
    .getByRole("button", { name: "Restore All" })
    .click();
  await expect
    .poll(() => readFile(join(workspace, "a.txt"), "utf8"))
    .toBe("original a\n");
});
