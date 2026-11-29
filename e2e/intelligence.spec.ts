import { expect, type Page } from "@playwright/test";
import { chmod, mkdir, readFile, writeFile } from "node:fs/promises";
import { join } from "node:path";
import { wsConnection } from "../src/host/wsConnection";
import { workspaceTest } from "./workspace-fixture";

const test = workspaceTest(
  async (root) => {
    await mkdir(join(root, "app"));
    await mkdir(join(root, "services"));
    await writeFile(
      join(root, "app", "index.ts"),
      "import { ApiClient } from '../services/client';\nexport const appName = 'Workspace';\nexport function start() { return new ApiClient(appName); }\n",
    );
    await writeFile(
      join(root, "services", "client.ts"),
      "import { appName } from '../app';\nexport class ApiClient { constructor(public name = appName) {} }\n",
    );
    const command = join(root, "index-agent");
    await writeFile(
      command,
      `#!/bin/sh
case "$1" in
  --version) echo "fixture 1"; exit 0 ;;
  auth) printf '%s\\n' '{"loggedIn":true,"subscriptionType":"test"}'; exit 0 ;;
esac
cat > "${join(root, "agent-prompt.txt")}"
printf '%s\\n' '{"type":"system","subtype":"init","session_id":"fixture"}' '{"type":"assistant","message":{"id":"done","content":[{"type":"text","text":"Received the reviewed context."}]}}' '{"type":"result","is_error":false,"usage":{"input_tokens":12,"output_tokens":4}}'
`,
    );
    await chmod(command, 0o755);
  },
  async ({ root, endpoint, token }) => {
    const host = wsConnection(endpoint, token);
    try {
      await host.call("settings.set", {
        scope: "user",
        key: "agents.claude.executable",
        value: join(root, "index-agent"),
      });
      await host.call("settings.set", {
        scope: "user",
        key: "agents.showCliIntegrations",
        value: true,
      });
    } finally {
      host.close();
    }
  },
);

async function command(page: Page, label: string) {
  await page.keyboard.press("Control+Shift+p");
  await page.locator("dialog[open] input").fill(label);
  await page
    .getByRole("option", { name: new RegExp(label) })
    .first()
    .click();
}

test("uses real symbols and import lines, and sends only attached memory and files", async ({
  page,
  workspace,
}) => {
  test.setTimeout(45_000);
  await page
    .getByRole("navigation", { name: "Activity" })
    .getByRole("button", { name: "Project Intelligence" })
    .click();
  const sidebar = page.getByRole("region", { name: "Project Intelligence" });
  await expect(sidebar.getByText(/3 files · \d+ symbols/)).toBeVisible();
  await sidebar
    .getByRole("textbox", { name: "Search symbols" })
    .fill("ApiClient");
  await expect(
    sidebar.getByRole("button", { name: /ApiClient/ }),
  ).toBeVisible();
  await page.screenshot({ path: "tmp/shots/p6c-symbols.png" });

  await page.keyboard.press("Control+t");
  await page
    .getByRole("combobox", { name: "Go to Workspace Symbol" })
    .fill("ApiClient");
  await page.getByRole("option", { name: /ApiClient.*services/ }).click();
  await expect(page.getByRole("tab", { name: "client.ts" })).toHaveAttribute(
    "aria-selected",
    "true",
  );

  await sidebar.getByRole("button", { name: "Architecture Map" }).click();
  const map = page.getByRole("region", { name: "Architecture Map" });
  await expect(map.locator("[data-dependency=true]")).toHaveCount(2);
  await map.getByRole("button", { name: "app", exact: true }).hover();
  const details = map.getByRole("complementary", { name: "Node dependencies" });
  const location = details.getByRole("button", { name: "app/index.ts:1" });
  await expect(location).toBeVisible();
  await page.screenshot({ path: "tmp/shots/p6c-map.png" });
  await location.click();
  await expect(
    page.getByRole("tab", { name: "index.ts", exact: true }),
  ).toHaveAttribute("aria-selected", "true");
  await page.getByRole("tab", { name: "Architecture Map" }).click();
  await map.getByRole("button", { name: "app", exact: true }).click();
  await expect(
    map.getByRole("button", { name: "index.ts", exact: true }),
  ).toBeVisible();

  await sidebar.getByRole("button", { name: "Project Memory" }).click();
  const memory = page.getByRole("region", { name: "Project Memory" });
  await memory.getByRole("button", { name: "Add Memory" }).click();
  const editor = page.getByRole("dialog", { name: "Add memory item" });
  await editor
    .getByRole("textbox", { name: "Memory title" })
    .fill("Workspace conventions");
  await editor
    .getByRole("textbox", { name: "Memory body" })
    .fill("Prefer the local ApiClient fixture.");
  await editor.getByRole("button", { name: "Save Memory" }).click();
  await expect(memory.getByText("Workspace conventions")).toBeVisible();
  await page.screenshot({ path: "tmp/shots/p6c-memory.png" });

  await command(page, "New Chat");
  const panel = page.getByRole("region", { name: "Agent panel" });
  const draft = panel.getByRole("textbox", { name: "Message the agent" });
  await expect(draft).toBeVisible();
  await expect(
    panel.getByRole("button", { name: "Project memory (1 items)" }),
  ).toHaveCount(0);
  await memory
    .getByRole("switch", { name: "Include project memory in agent drafts" })
    .click();
  const chip = panel.getByRole("button", { name: "Project memory (1 items)" });
  await expect(chip).toBeVisible();
  await chip.click();
  await expect(
    page.getByRole("dialog", { name: "Review Project Memory Attachment" }),
  ).toContainText("Prefer the local ApiClient fixture.");
  await page.getByRole("button", { name: "Back to draft" }).click();

  await draft.fill("Find ApiClient");
  await panel.getByRole("button", { name: "Find Relevant Files…" }).click();
  const relevant = page.getByRole("dialog", { name: "Find Relevant Files" });
  await expect(
    relevant.getByRole("textbox", { name: "Context query" }),
  ).toHaveValue("Find ApiClient");
  await relevant
    .getByRole("checkbox", {
      name: /services\/client\.ts.*symbol name match: ApiClient/,
    })
    .check();
  await relevant.getByRole("button", { name: "Attach Selected Files" }).click();
  await expect(
    panel.getByRole("button", { name: "Remove client.ts context" }),
  ).toBeVisible();
  await panel.getByRole("button", { name: "Send", exact: true }).click();
  await expect(panel.getByText("Received the reviewed context.")).toBeVisible();
  const prompt = await readFile(join(workspace, "agent-prompt.txt"), "utf8");
  expect(prompt).toContain("File: services/client.ts");
  expect(prompt).toContain("Prefer the local ApiClient fixture.");
});
