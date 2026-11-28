import { expect } from "@playwright/test";
import type { Page } from "@playwright/test";
import { chmod, mkdir, readFile, writeFile } from "node:fs/promises";
import { join } from "node:path";
import { workspaceTest } from "./workspace-fixture";

const ink: { [key: string]: unknown; colors: Record<string, string> } =
  JSON.parse(
    await readFile(
      new URL("../src/design/themes/ink.json", import.meta.url),
      "utf8",
    ),
  );

const test = workspaceTest(async (root) => {
  await mkdir(join(root, "src"));
  await writeFile(
    join(root, "index.ts"),
    '// Settings fixture\nexport const amount = 12;\nexport const currency = "USD";\n',
  );
  await writeFile(join(root, "build.sh"), "#!/bin/sh\nexit 0\n");
  await chmod(join(root, "build.sh"), 0o755);
});

const categories = (page: Page) =>
  page.getByRole("navigation", { name: "Settings categories" });
const token = async (page: Page, name: string) =>
  page.evaluate(
    (key) =>
      getComputedStyle(document.documentElement).getPropertyValue(key).trim(),
    name,
  );
const line = (page: Page) =>
  page.locator(".monaco-editor .view-lines .view-line").first();
const openFile = async (page: Page) => {
  await page.getByRole("treeitem", { name: "index.ts", exact: true }).click();
  await expect(line(page)).toContainText("Settings fixture");
};
const openSettings = async (page: Page) => {
  await page.keyboard.press("Control+Comma");
  await expect(
    page.getByRole("tab", { name: "Settings", exact: true }),
  ).toHaveAttribute("aria-selected", "true");
};
async function numeric(page: Page, label: string, value: string) {
  const field = page.getByRole("spinbutton", { name: label, exact: true });
  await field.fill(value);
  await field.press("Enter");
  await expect(field).toHaveValue(value);
}

test("editor size persists and workspace tab size inherits then overrides User", async ({
  page,
  workspace,
}) => {
  expect(workspace).toBeTruthy();
  await openFile(page);
  await openSettings(page);
  await categories(page).getByRole("button", { name: "Editor" }).click();
  await numeric(page, "Font Size", "16");
  await numeric(page, "Tab Size", "4");
  await page.getByRole("switch", { name: "Detect Indentation" }).click();
  await expect(
    page.getByRole("switch", { name: "Detect Indentation" }),
  ).toHaveAttribute("aria-checked", "false");
  await page.screenshot({ path: "tmp/shots/m4b-settings.png" });
  await page.getByRole("button", { name: "Workspace", exact: true }).click();
  const tabSize = page.getByRole("spinbutton", { name: "Tab Size" });
  await expect(tabSize).toHaveValue("4");
  await expect(tabSize.locator("xpath=../..")).toContainText(
    "inherited from User",
  );
  await numeric(page, "Tab Size", "6");
  await page.getByRole("tab", { name: "index.ts" }).click();
  await expect(line(page)).toHaveCSS("font-size", "16px");
  await expect(page.getByRole("button", { name: "Spaces: 6" })).toBeVisible();
  await page.reload();
  await expect(
    page.getByRole("tab", { name: "Settings", exact: true }),
  ).toBeVisible();
  await page.getByRole("tab", { name: "index.ts" }).click();
  await expect(line(page)).toHaveCSS("font-size", "16px");
  await expect(page.getByRole("button", { name: "Spaces: 6" })).toBeVisible();
});

test("applies Paper across the shell and imports valid themes only", async ({
  page,
  workspace,
}) => {
  expect(workspace).toBeTruthy();
  await openFile(page);
  await openSettings(page);
  await categories(page)
    .getByRole("button", { name: "Themes", exact: true })
    .click();
  const paper = page.getByRole("radio", { name: /Viscosity Paper/ });
  await paper.click();
  await expect(paper).toBeChecked();
  await expect.poll(() => token(page, "--vc-bg-0")).toBe("#ffffff");
  await page.screenshot({ path: "tmp/shots/m4b-themes.png" });
  await page.reload();
  await expect.poll(() => token(page, "--vc-bg-0")).toBe("#ffffff");
  await page.getByRole("tab", { name: "index.ts" }).click();
  await expect(line(page)).toBeVisible();
  await page.keyboard.press("Control+Backquote");
  await expect(page.locator(".xterm-helper-textarea")).toBeFocused();
  await page.keyboard.type("ls --color=always -la");
  await page.keyboard.press("Enter");
  await expect(page.locator(".xterm-rows")).toContainText("build.sh");
  await page.screenshot({ path: "tmp/shots/m4b-paper.png" });
  await page.keyboard.press("Control+Backquote");

  await openSettings(page);
  await categories(page)
    .getByRole("button", { name: "Themes", exact: true })
    .click();
  await page.getByRole("button", { name: "Import Theme…" }).click();
  const modal = page.getByRole("dialog", { name: "Import Theme" });
  const json = modal.getByRole("textbox", { name: "Theme JSON" });
  await json.fill("{bad");
  await modal.getByRole("button", { name: "Import", exact: true }).click();
  await expect(modal.getByRole("alert")).toHaveText("Enter valid theme JSON.");
  await expect(
    page.locator('[role="radiogroup"] input[type=radio]'),
  ).toHaveCount(7);
  const custom = {
    ...ink,
    id: "midnight",
    name: "Midnight",
    colors: { ...ink.colors, "bg-0": "#232536" },
  };
  await json.fill(JSON.stringify(custom));
  await modal.getByRole("button", { name: "Import", exact: true }).click();
  await expect(page.getByRole("radio", { name: /Midnight/ })).toBeChecked();
  await expect.poll(() => token(page, "--vc-bg-0")).toBe("#232536");
});

test("records a keyboard override, persists it, and resets to the default", async ({
  page,
  workspace,
}) => {
  expect(workspace).toBeTruthy();
  await openSettings(page);
  await categories(page)
    .getByRole("button", { name: "Keyboard Shortcuts" })
    .click();
  const filter = page.getByRole("textbox", {
    name: "Filter keyboard shortcuts",
  });
  await filter.fill("Toggle Sidebar");
  const row = page.getByRole("row", { name: /View: Toggle Sidebar/ });
  await row.getByRole("button", { name: "Record" }).click();
  await expect(row).toContainText("Press a chord");
  await page.keyboard.press("Control+Alt+B");
  await expect(row).toContainText("Ctrl+Alt+B");
  await expect(row).toContainText("User");
  await page.screenshot({ path: "tmp/shots/m4b-keybindings.png" });

  const explorer = page.getByRole("tree", { name: "workspace" });
  await expect(explorer).toBeVisible();
  await page.keyboard.press("Control+B");
  await expect(explorer).toBeVisible();
  await page.keyboard.press("Control+Alt+B");
  await expect(explorer).toBeHidden();
  await page.reload();
  await expect(
    page.getByRole("tab", { name: "Settings", exact: true }),
  ).toBeVisible();
  const initiallyVisible = await explorer.isVisible();
  await page.keyboard.press("Control+B");
  await expect.poll(() => explorer.isVisible()).toBe(initiallyVisible);
  await page.keyboard.press("Control+Alt+B");
  await expect.poll(() => explorer.isVisible()).toBe(!initiallyVisible);
  if (initiallyVisible) {
    await page.keyboard.press("Control+Alt+B");
    await expect(explorer).toBeVisible();
  }
  await categories(page)
    .getByRole("button", { name: "Keyboard Shortcuts" })
    .click();
  await filter.fill("Toggle Sidebar");
  await row.getByRole("button", { name: "Reset" }).click();
  await expect(row).toContainText("Ctrl+B");
  await expect(row).toContainText("Default");
  await page.keyboard.press("Control+B");
  await expect(explorer).toBeHidden();
});
