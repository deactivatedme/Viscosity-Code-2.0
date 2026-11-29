import { expect } from "@playwright/test";
import { writeFile } from "node:fs/promises";
import { join } from "node:path";
import { workspaceTest } from "./workspace-fixture";

const test = workspaceTest(
  (root) => writeFile(join(root, "notes-index.md"), "# Notes\n"),
  undefined,
  false,
  { profile: null },
);

test("the browser title bar opens search and toggles the sidebar", async ({
  page,
  workspace,
}) => {
  expect(workspace).toBeTruthy();
  const bar = page.getByRole("banner", { name: "Title bar" });
  await expect(bar).toBeVisible();
  // Browser and ws hosts get the same bar without window controls or dragging.
  await expect(bar.getByRole("group", { name: "Window" })).toHaveCount(0);
  await expect(bar).not.toHaveAttribute("data-tauri-drag-region");
  expect(
    await bar.evaluate((node) => node.getBoundingClientRect().height),
  ).toBe(40);

  // The expanded sidebar's header is the bar's left segment; the brand is shown once.
  await expect(bar.getByText("Viscosity Code", { exact: true })).toHaveCount(1);
  const toggle = bar.getByRole("button", { name: "Collapse sidebar" });
  const sidebar = page.getByRole("complementary", { name: "Agents" });
  const width = () =>
    sidebar.evaluate((node) => node.getBoundingClientRect().width);
  expect(await width()).toBeGreaterThan(200);
  await toggle.click();
  await expect(
    bar.getByRole("button", { name: "Expand sidebar" }),
  ).toHaveAttribute("aria-pressed", "false");
  await expect.poll(width).toBeLessThan(60);
  await expect(bar.getByText("Viscosity Code", { exact: true })).toBeVisible();
  await bar.getByRole("button", { name: "Expand sidebar" }).click();
  await expect.poll(width).toBeGreaterThan(200);

  // Search: commands and files in one list, grouped into sections.
  await bar.getByRole("button", { name: "Search or run a command" }).click();
  const input = page.getByRole("combobox", {
    name: "Search files or run a command",
  });
  await expect(input).toBeFocused();
  const list = page.getByRole("listbox", {
    name: "Search files or run a command",
  });
  await expect(list.getByText("Commands", { exact: true })).toBeVisible();
  await input.fill("notes-index");
  await expect(list.getByText("Files", { exact: true })).toBeVisible();
  await expect(
    list.getByRole("option", { name: /notes-index\.md/ }),
  ).toHaveAttribute("aria-selected", "true");
  await input.press("Enter");
  await expect(
    page.getByRole("main", { name: "Workbench" }).locator(".view-lines"),
  ).toContainText("Notes");

  // The same palette runs commands.
  await page.keyboard.press("Control+k");
  await input.fill("toggle sidebar");
  await input.press("Enter");
  await expect(
    bar.getByRole("button", { name: "Expand sidebar" }),
  ).toBeVisible();

  // Tooltips: inverted surface after the open delay.
  await bar.getByRole("button", { name: "Expand sidebar" }).hover();
  await expect(page.getByRole("tooltip")).toHaveText(/Expand sidebar/);
});
