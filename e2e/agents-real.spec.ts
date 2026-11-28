import { executableOnPath } from "./tools";
import { expect } from "@playwright/test";
import { mkdir, readFile, writeFile } from "node:fs/promises";
import { join } from "node:path";
import { workspaceTest } from "./workspace-fixture";

const test = workspaceTest(
  async (root) => {
    await mkdir(join(root, ".claude"));
    await writeFile(join(root, "diff-sample.txt"), "before marker\n");
    await writeFile(
      join(root, ".claude", "settings.json"),
      JSON.stringify({ permissions: { ask: ["Bash(echo vc-ui-perm)"] } }),
    );
  },
  undefined,
  true,
);

test.skip(
  process.env.VISCOSITY_REAL_AGENTS !== "1",
  "Real CLI verification is opt-in",
);

test.skip(
  !executableOnPath("claude"),
  "The optional Claude Code CLI is not installed",
);

test("real Claude manages files and requests interactive permission", async ({
  page,
  workspace,
}) => {
  test.setTimeout(90_000);
  await page
    .getByRole("navigation", { name: "Activity" })
    .getByRole("button", { name: "Agents", exact: true })
    .click();
  const sidebar = page.getByRole("region", { name: "Agents view" });
  await expect(
    sidebar.getByRole("region", { name: "Claude Code (CLI)" }),
  ).toContainText("Signed in");
  await sidebar.getByRole("button", { name: "New Chat", exact: true }).click();
  const panel = page.getByRole("region", { name: "Agent panel" });
  const mode = panel.getByRole("button", { name: "Permission mode" });
  await mode.click();
  await panel.getByRole("option", { name: "Accept Edits" }).click();
  await expect(mode).toHaveText("Accept Edits");
  const model = panel.getByRole("combobox", { name: "Model" });
  await model.fill("haiku");
  await model.press("Enter");
  await expect(model).toHaveValue("haiku");
  await expect(page.getByRole("contentinfo")).toContainText(
    "Claude Code (CLI) · haiku",
  );
  const input = panel.getByRole("textbox", { name: "Message the agent" });
  await input.fill(
    "Use Write to create hello-agent.txt with exactly hi and no newline. Then use Read and Edit to replace before marker with after marker in diff-sample.txt. Do not use agents.",
  );
  await input.press("Enter");
  await page
    .getByRole("navigation", { name: "Activity" })
    .getByRole("button", { name: "Explorer", exact: true })
    .click();
  await expect(
    page.getByRole("treeitem", { name: "hello-agent.txt" }),
  ).toBeVisible({ timeout: 40_000 });
  expect(await readFile(join(workspace, "hello-agent.txt"), "utf8")).toBe("hi");
  const activity = page.getByRole("navigation", { name: "Activity" });
  await page.getByRole("treeitem", { name: "hello-agent.txt" }).click();
  await expect(page.locator(".monaco-editor .view-lines")).toContainText("hi");
  const edit = panel
    .locator("details")
    .filter({ has: page.locator("summary", { hasText: /Edit.*diff-sample/ }) })
    .first();
  await edit.locator("summary").click();
  await expect(edit.getByLabel("File patch")).toContainText("after marker");
  await expect(
    panel.getByText("reported by CLI", { exact: false }).last(),
  ).toBeVisible();
  await activity.getByRole("button", { name: "Explorer", exact: true }).click();
  await expect(
    panel.getByRole("button", { name: "Stop", exact: true }),
  ).toHaveCount(0);
  await expect(mode).toBeEnabled();
  await page.screenshot({ path: "tmp/shots/p2a-agents-conversation.png" });
  await mode.click();
  await panel.getByRole("option", { name: "Ask", exact: true }).click();
  await expect(mode).toHaveText("Ask");
  await input.fill(
    "Use Bash to run exactly echo vc-ui-perm. If denied, stop. Do not use other tools or agents.",
  );
  await input.press("Enter");
  const permission = panel.getByRole("region", { name: "Permission required" });
  await expect(permission).toContainText("echo vc-ui-perm", {
    timeout: 40_000,
  });
  await page.screenshot({ path: "tmp/shots/p2a-agents-permission.png" });
  await permission.getByRole("button", { name: "Allow", exact: true }).click();
  await expect(permission).toContainText("Decision: allow");
  const tool = panel
    .locator("details")
    .filter({ has: page.locator("summary", { hasText: "echo vc-ui-perm" }) });
  await tool.locator("summary").click();
  await expect(
    tool.locator("pre").filter({ hasText: /^vc-ui-perm$/ }),
  ).toBeVisible({ timeout: 35_000 });
});
