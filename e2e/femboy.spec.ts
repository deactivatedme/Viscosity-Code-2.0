import { expect } from "@playwright/test";
import { chmod, mkdir, writeFile } from "node:fs/promises";
import { join } from "node:path";
import {
  canvasSample,
  choose,
  openSettings,
  token,
  wallpaperPng,
} from "./background-fixture";
import { workspaceTest } from "./workspace-fixture";

const test = workspaceTest(async (root) => {
  await mkdir(join(root, "src"));
  await writeFile(
    join(root, "index.ts"),
    [
      "// Workspace preview with a custom appearance.",
      "type Plan = { title: string; minutes: number };",
      "",
      "class Schedule {",
      "  constructor(readonly plans: Plan[]) {}",
      "",
      "  total(): number {",
      "    return this.plans.reduce((time, plan) => time + plan.minutes, 0);",
      "  }",
      "}",
      "",
      'const morning = new Schedule([{ title: "Make something", minutes: 25 }]);',
      "export { morning, Schedule };",
      "",
    ].join("\n"),
  );
  await writeFile(join(root, "build.sh"), "#!/bin/sh\nexit 0\n");
  await chmod(join(root, "build.sh"), 0o755);
});

test("Femboy Mode animates, persists, changes variant and restores the previous appearance", async ({
  page,
  workspace,
}) => {
  await openSettings(page, "Appearance");
  const mode = page.getByRole("switch", { name: "Femboy Mode ♡" });
  await expect(mode).toHaveAttribute("aria-checked", "false");
  await mode.click();
  await expect(mode).toHaveAttribute("aria-checked", "true");
  await expect.poll(() => token(page, "--vc-accent")).toBe("#ff4f9a");
  await expect.poll(() => token(page, "--vc-radius-2")).toBe("10px");
  const canvas = page.locator('canvas[data-animation="petals"]');
  await expect
    .poll(async () => (await canvasSample(canvas)).pixels)
    .toBeGreaterThan(0);
  const first = await canvasSample(canvas);
  await page.waitForTimeout(500);
  expect((await canvasSample(canvas)).checksum).not.toBe(first.checksum);

  await page.getByRole("button", { name: /^Close Settings/ }).click();
  await expect(
    page.getByText("Nothing open yet~ pick a file, nya", { exact: false }),
  ).toBeVisible();
  await page.keyboard.press("F1");
  const palette = page.getByRole("combobox", {
    name: "Type a command, pwease~",
  });
  await expect(palette).toBeVisible();
  await palette.fill("Close Workspace");
  await palette.press("Enter");
  await expect(page.getByText(/Haiii~! Open a folder/)).toBeVisible();
  await expect(
    page.getByRole("button", { name: /Open Folder~/ }),
  ).toBeVisible();
  await expect(
    page.getByText("workspace", { exact: true }).first(),
  ).toBeVisible();
  await page.screenshot({ path: "tmp/shots/m4c-femboy-welcome.png" });

  await page.reload();
  await expect(page.getByText(/Haiii~! Open a folder/)).toBeVisible();
  await expect.poll(() => token(page, "--vc-accent")).toBe("#ff4f9a");
  await expect
    .poll(async () => (await canvasSample(canvas)).pixels)
    .toBeGreaterThan(0);
  await page.keyboard.press("Control+O");
  const folder = page.getByRole("textbox", { name: "Folder path on host" });
  await folder.fill(workspace);
  await folder.press("Enter");
  await expect(page.getByRole("tree")).toBeVisible();

  await openSettings(page, "Background");
  const filePicker = page.getByLabel("Add background images");
  await filePicker.setInputFiles({
    name: "orchid.png",
    mimeType: "image/png",
    buffer: wallpaperPng(),
  });
  const tile = page.getByText("orchid.png", { exact: true });
  await expect(tile).toBeVisible();
  const slideshow = page.getByRole("switch", { name: "Slideshow" });
  if ((await slideshow.getAttribute("aria-checked")) === "true")
    await slideshow.click();
  await page.getByRole("button", { name: "orchid.png", exact: true }).click();
  await expect(page.locator('img[data-wallpaper^="user:"]')).toBeAttached();
  await filePicker.setInputFiles({
    name: "not-an-image.png",
    mimeType: "image/png",
    buffer: Buffer.from("plain text"),
  });
  await expect(
    page.getByText("Choose a PNG, JPEG, WebP, or GIF image"),
  ).toBeVisible();
  await expect(page.getByText("not-an-image.png", { exact: true })).toHaveCount(
    0,
  );
  await page.getByRole("button", { name: "Dismiss notification" }).click();

  // Use the owner's wallpaper in the editor shots when available. The uploaded fixture is sufficient otherwise.
  const builtin = page.getByRole("button", { name: "femboy/01", exact: true });
  if (await builtin.count()) {
    await builtin.click();
    await expect(
      page.locator('img[data-wallpaper="builtin:femboy/01"]'),
    ).toBeAttached();
  }
  await page.getByRole("treeitem", { name: "index.ts" }).click();
  await expect(page.locator(".monaco-editor .view-lines")).toContainText(
    "Workspace preview",
  );
  await page.keyboard.press("Control+Backquote");
  await expect(page.locator(".xterm-helper-textarea")).toBeFocused();
  await page.keyboard.type("ls --color=always -la");
  await page.keyboard.press("Enter");
  await expect(page.locator(".xterm-rows")).toContainText("build.sh");
  await expect
    .poll(async () => (await canvasSample(canvas)).pixels)
    .toBeGreaterThan(0);
  await page.screenshot({ path: "tmp/shots/m4c-femboy-editor.png" });

  await page.getByRole("tab", { name: /Settings/ }).click();
  const appearance = page
    .getByRole("navigation", { name: "Settings categories" })
    .getByRole("button", { name: "Appearance", exact: true });
  await appearance.click();
  await choose(page, "Femboy Variant", "night");
  await expect.poll(() => token(page, "--vc-accent")).toBe("#ff6fb1");
  await expect.poll(() => token(page, "--vc-bg-0-solid")).toBe("#1a0b14");
  await page.getByRole("tab", { name: "index.ts" }).click();
  await expect(page.locator(".monaco-editor .view-lines")).toContainText(
    "Workspace preview",
  );
  await expect(page.locator("img[data-wallpaper]")).toBeAttached();
  await page.screenshot({ path: "tmp/shots/m4c-femboy-night.png" });

  await page.getByRole("tab", { name: /Settings/ }).click();
  await appearance.click();
  await choose(page, "Motion", "off");
  await expect.poll(async () => (await canvasSample(canvas)).pixels).toBe(0);
  await mode.click();
  await expect(mode).toHaveAttribute("aria-checked", "false");
  await expect.poll(() => token(page, "--vc-accent")).toBe("#e8e8ea");
  await expect(canvas).toHaveCount(0);
  await page.keyboard.press("F1");
  await expect(
    page.getByRole("combobox", { name: "Type a command", exact: true }),
  ).toBeVisible();
});
