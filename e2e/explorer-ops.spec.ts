import { expect } from "@playwright/test";
import type { Page } from "@playwright/test";
import { access, mkdir, readFile, writeFile } from "node:fs/promises";
import { join } from "node:path";
import { workspaceTest } from "./workspace-fixture";

const test = workspaceTest(async (root) => {
  await mkdir(join(root, "target"));
  await writeFile(join(root, "name.txt"), "original contents\n");
  await writeFile(join(root, "move.txt"), "moving\n");
});

const row = (page: Page, name: string) =>
  page.getByRole("treeitem", { name, exact: true });
const editor = (page: Page) => page.locator(".monaco-editor .view-lines");
const exists = (path: string) =>
  access(path).then(
    () => true,
    () => false,
  );

test("creates a nested file and renames its dirty model without losing undo", async ({
  page,
  workspace,
}) => {
  await page.getByRole("button", { name: "New File", exact: true }).click();
  const input = page.getByRole("textbox", { name: "New file name" });
  await input.fill("a/b/new.ts");
  await input.press("Enter");
  const old = join(workspace, "a/b/new.ts");
  const next = join(workspace, "a/b/renamed.ts");
  await expect.poll(() => exists(old)).toBe(true);
  await expect(page.getByRole("tab", { name: "new.ts" })).toBeVisible();
  await expect(
    page.getByRole("textbox", { name: /Text editor: .*new\.ts$/ }),
  ).toBeFocused();
  await page.keyboard.insertText("const unsaved = 42;");
  await expect(page.locator("[data-dirty]")).toHaveCount(1);
  await row(page, "new.ts").focus();
  await page.keyboard.press("F2");
  const rename = page.getByRole("textbox", { name: "Rename file" });
  await expect(rename).toHaveValue("new.ts");
  expect(
    await rename.evaluate((node) => [
      (node as HTMLInputElement).selectionStart,
      (node as HTMLInputElement).selectionEnd,
    ]),
  ).toEqual([0, 3]);
  await page.screenshot({ path: "tmp/shots/m4a-inline-rename.png" });
  await rename.fill("renamed.ts");
  await rename.press("Enter");
  await expect(page.getByRole("tab", { name: "renamed.ts" })).toBeVisible();
  await expect(editor(page)).toContainText("unsaved");
  await expect(page.locator("[data-dirty]")).toHaveCount(1);
  await page.getByRole("tab", { name: "renamed.ts" }).click();
  await expect(
    page.getByRole("textbox", { name: /Text editor: .*renamed\.ts$/ }),
  ).toBeFocused();
  const complete = await editor(page).textContent();
  await page.keyboard.press("Control+Z");
  await expect.poll(() => editor(page).textContent()).not.toBe(complete);
  await page.keyboard.press("Control+Shift+Z");
  await expect.poll(() => editor(page).textContent()).toBe(complete);
  await page.keyboard.press("Control+S");
  await expect.poll(() => readFile(next, "utf8")).toContain("unsaved");
  expect(await exists(old)).toBe(false);
});

test("Delete is scoped to Explorer and uses the trash or explicit fallback", async ({
  page,
  workspace,
}) => {
  await row(page, "name.txt").click();
  await expect(editor(page)).toContainText("original contents");
  await page.keyboard.press("Delete");
  await expect(page.getByRole("dialog")).toHaveCount(0);
  expect(await exists(join(workspace, "name.txt"))).toBe(true);
  // Save makes the optional editor keystroke clean before testing close-on-delete.
  await page.keyboard.press("Control+S");
  await expect(page.locator("[data-dirty]")).toHaveCount(0);
  await row(page, "name.txt").focus();
  await page.keyboard.press("Delete");
  await page.getByRole("button", { name: "Move to Trash" }).click();
  await expect
    .poll(
      async () =>
        !(await exists(join(workspace, "name.txt"))) ||
        (await page
          .getByRole("button", { name: "Delete Permanently" })
          .isVisible()),
    )
    .toBe(true);
  const fallback = page.getByRole("button", { name: "Delete Permanently" });
  if (await fallback.isVisible()) {
    console.log("M4a delete path: permanent fallback");
    await fallback.click();
  } else console.log("M4a delete path: system trash");
  await expect(row(page, "name.txt")).toHaveCount(0);
  await expect(page.getByRole("tab", { name: "name.txt" })).toHaveCount(0);
});

test("cuts into a folder and copies two collision-safe names", async ({
  page,
  workspace,
}) => {
  await row(page, "move.txt").focus();
  await page.keyboard.press("Control+X");
  await expect(row(page, "move.txt")).toHaveAttribute("data-cut", "true");
  await row(page, "target").focus();
  await page.keyboard.press("Control+V");
  await expect
    .poll(() => exists(join(workspace, "target/move.txt")))
    .toBe(true);
  expect(await exists(join(workspace, "move.txt"))).toBe(false);
  await row(page, "name.txt").focus();
  await page.keyboard.press("Control+C");
  await page.keyboard.press("Control+V");
  await expect(row(page, "name copy.txt")).toBeVisible();
  await page.keyboard.press("Control+V");
  await expect(row(page, "name copy 2.txt")).toBeVisible();
  expect(await readFile(join(workspace, "name copy 2.txt"), "utf8")).toBe(
    "original contents\n",
  );
});

test("drops a file onto a folder", async ({ page, workspace }) => {
  await row(page, "move.txt").dragTo(row(page, "target"));
  await expect
    .poll(() => exists(join(workspace, "target/move.txt")))
    .toBe(true);
  expect(await exists(join(workspace, "move.txt"))).toBe(false);
});

test("context menu lists file commands and creates a folder", async ({
  page,
  workspace,
}) => {
  await row(page, "name.txt").click({ button: "right" });
  const menu = page.getByRole("menu");
  for (const name of [
    "New File",
    "New Folder",
    "Cut",
    "Copy",
    "Paste",
    "Copy Path",
    "Copy Relative Path",
    "Rename",
    "Delete",
  ]) {
    await expect(
      menu.getByRole("menuitem", {
        name: new RegExp(`^${name}(?: Ctrl| F2| Delete|$)`),
      }),
    ).toBeVisible();
  }
  await page.screenshot({ path: "tmp/shots/m4a-context-menu.png" });
  await menu.getByRole("menuitem", { name: "New Folder" }).click();
  const input = page.getByRole("textbox", { name: "New folder name" });
  await input.fill("created");
  await input.press("Enter");
  await expect(row(page, "created")).toBeVisible();
  expect(await exists(join(workspace, "created"))).toBe(true);
});
