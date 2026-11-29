import { expect, type Page } from "@playwright/test";
import { chmod, cp, readFile, writeFile } from "node:fs/promises";
import { join, resolve } from "node:path";
import { wsConnection } from "../src/host/wsConnection";
import { workspaceTest } from "./workspace-fixture";

const test = workspaceTest(
  async (root) => {
    await cp(resolve("extensions/template"), join(root, "sample"), {
      recursive: true,
    });
    await writeFile(
      join(root, "notes.txt"),
      "This is the selected workspace text.\n",
    );
    const fixture = join(root, "agent");
    await writeFile(
      fixture,
      `#!/bin/sh
case "$1" in
  --version) echo "fixture 1" ;;
  auth) printf '%s\\n' '{"loggedIn":true,"subscriptionType":"test"}' ;;
  *) exit 1 ;;
esac
`,
    );
    await chmod(fixture, 0o755);
  },
  async ({ root, endpoint, token }) => {
    const host = wsConnection(endpoint, token);
    try {
      await host.call("settings.set", {
        scope: "user",
        key: "agents.claude.executable",
        value: join(root, "agent"),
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

async function palette(page: Page, label: string) {
  await page.keyboard.press("Control+Shift+p");
  const input = page.locator("dialog[open] input");
  await input.fill(label);
  return page.getByRole("option", { name: new RegExp(label) });
}

async function inspect(page: Page, path: string) {
  await page.getByRole("button", { name: "Install from Folder…" }).click();
  const dialog = page.getByRole("dialog", {
    name: "Install Extension from Folder",
  });
  await dialog
    .getByRole("textbox", { name: "Extension folder path" })
    .fill(path);
  await dialog.getByRole("button", { name: "Inspect", exact: true }).click();
  return page.getByRole("dialog", { name: "Review Extension" });
}

test("reviews, installs and disables declarative contributions", async ({
  page,
  workspace,
}) => {
  test.setTimeout(45_000);
  await page.keyboard.press("Control+,");
  const categories = page.getByRole("navigation", {
    name: "Settings categories",
  });
  await categories
    .getByRole("button", { name: "Extensions", exact: true })
    .click();
  const review = await inspect(page, "sample");
  const allow = review.getByRole("checkbox", { name: /process/ });
  const install = review.getByRole("button", { name: "Install and Enable" });
  await expect(
    review.getByText('["node","--version"]', { exact: true }),
  ).toBeVisible();
  await expect(install).toBeDisabled();
  await allow.check();
  await expect(install).toBeEnabled();
  await page.screenshot({ path: "tmp/shots/p6c-extension-review.png" });
  await install.click();
  await expect(
    page.getByRole("article", { name: "Workbench Essentials" }),
  ).toBeVisible();
  await categories.getByRole("button", { name: "Themes", exact: true }).click();
  const theme = page.getByRole("radio", { name: /Workbench Blue/ });
  await theme.click();
  await expect(theme).toBeChecked();
  await expect
    .poll(() =>
      page
        .locator("html")
        .evaluate((el) =>
          getComputedStyle(el).getPropertyValue("--vc-accent").trim(),
        ),
    )
    .toBe("#5c9dee");
  await (await palette(page, "Show Node Version")).click();
  await expect(page.getByLabel("Tasks output", { exact: true })).toContainText(
    process.version,
  );

  await page.getByRole("treeitem", { name: "notes.txt" }).dblclick();
  const lines = page.locator(".monaco-editor .view-lines");
  await lines.click();
  await page.keyboard.press("Control+Home");
  await page.keyboard.press("Shift+End");
  await (await palette(page, "Explain Selection")).click();
  await expect(
    page.getByRole("textbox", { name: "Message the agent" }),
  ).toHaveValue(
    /Explain this selection from notes.txt:\n\nThis is the selected workspace text\./,
  );

  await page.getByRole("tab", { name: "Settings", exact: true }).click();
  await categories
    .getByRole("button", { name: "Extensions", exact: true })
    .click();
  await page
    .getByRole("switch", { name: "Enable Workbench Essentials" })
    .click();
  await expect(
    page.getByRole("switch", { name: "Enable Workbench Essentials" }),
  ).not.toBeChecked();
  await categories.getByRole("button", { name: "Themes", exact: true }).click();
  await expect(theme).toHaveCount(0);
  const removed = await palette(page, "Show Node Version");
  await expect(removed).toHaveCount(0);
  await page.keyboard.press("Escape");

  const manifestPath = join(workspace, "sample", "viscosity-extension.json");
  const manifest = JSON.parse(await readFile(manifestPath, "utf8"));
  manifest.apiVersion = 2;
  manifest.permissions = [];
  await writeFile(manifestPath, JSON.stringify(manifest));
  await categories
    .getByRole("button", { name: "Extensions", exact: true })
    .click();
  const rejected = await inspect(page, "sample");
  await expect(rejected.getByText("apiVersion must be 1")).toBeVisible();
  await expect(rejected.getByText(/requires process permission/)).toBeVisible();
  await expect(
    rejected.getByRole("button", { name: "Install and Enable" }),
  ).toBeDisabled();
});
