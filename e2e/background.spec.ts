import { expect } from "@playwright/test";
import { writeFile } from "node:fs/promises";
import { join } from "node:path";
import {
  canvasSample,
  choose,
  openSettings,
  token,
  wallpaperPng,
} from "./background-fixture";
import { workspaceTest } from "./workspace-fixture";

const test = workspaceTest((root) =>
  writeFile(
    join(root, "index.ts"),
    "// Ink background test\nexport const stars = 200;\n",
  ),
);

test("Ink stars really animate in the editor", async ({ page, workspace }) => {
  expect(workspace).toBeTruthy();
  await openSettings(page, "Background");
  await choose(page, "Animation", "stars");
  await choose(page, "Animation Density", "high");
  await page.getByRole("treeitem", { name: "index.ts" }).click();
  await expect(page.locator(".monaco-editor .view-lines")).toContainText(
    "Ink background test",
  );
  expect(await token(page, "--vc-accent")).toBe("#e8e8ea");
  const canvas = page.locator('canvas[data-animation="stars"]');
  await expect
    .poll(async () => (await canvasSample(canvas)).pixels)
    .toBeGreaterThan(0);
  const first = await canvasSample(canvas);
  await expect
    .poll(async () => (await canvasSample(canvas)).checksum)
    .not.toBe(first.checksum);
  await page.screenshot({ path: "tmp/shots/m4c-stars-ink.png" });
});

test("uploaded wallpapers make the editor surface translucent until None is selected", async ({
  page,
  workspace,
}) => {
  expect(workspace).toBeTruthy();
  await openSettings(page, "Background");
  await page.getByLabel("Add background images").setInputFiles({
    name: "sunset.png",
    mimeType: "image/png",
    buffer: wallpaperPng(),
  });
  await page.getByRole("button", { name: "sunset.png", exact: true }).click();
  await expect(page.locator("img[data-wallpaper]")).toBeAttached();
  await page.screenshot({ path: "tmp/shots/m4c-background-settings.png" });
  await page.getByRole("treeitem", { name: "index.ts" }).click();
  const editor = page.locator(".monaco-editor").first();
  await expect(editor).toBeVisible();
  const alpha = () =>
    editor.evaluate((node) => {
      const canvas = document.createElement("canvas");
      canvas.width = canvas.height = 1;
      const ctx = canvas.getContext("2d")!;
      ctx.fillStyle = getComputedStyle(node).backgroundColor;
      ctx.fillRect(0, 0, 1, 1);
      return ctx.getImageData(0, 0, 1, 1).data[3];
    });
  await expect.poll(alpha).toBeLessThan(255);
  await openSettings(page, "Background");
  await page.getByRole("button", { name: "None", exact: true }).click();
  await expect(page.locator("img[data-wallpaper]")).toHaveCount(0);
  await page.getByRole("tab", { name: "index.ts" }).click();
  await expect.poll(alpha).toBe(255);
});

test("explains system-reduced motion and starts petals when asked", async ({
  page,
  workspace,
}) => {
  expect(workspace).toBeTruthy();
  await page.emulateMedia({ reducedMotion: "reduce" });
  await openSettings(page, "Appearance");
  await page
    .getByRole("group", { name: "Settings scope" })
    .getByRole("button", { name: "Workspace" })
    .click();
  await choose(page, "Motion", "off");
  await expect(page.locator("html")).toHaveAttribute("data-motion", "off");
  await choose(page, "Motion", "system");
  await openSettings(page, "Background");
  await choose(page, "Animation", "petals");
  const paused = page.getByText(
    "Animation paused: your system asks for reduced motion",
  );
  await expect(paused).toBeVisible();
  const canvas = page.locator('canvas[data-animation="petals"]');
  expect((await canvasSample(canvas)).pixels).toBe(0);
  await page.getByRole("button", { name: "Play anyway" }).click();
  await expect(page.locator("html")).toHaveAttribute("data-motion", "on");
  await expect(paused).toBeHidden();
  await expect
    .poll(async () => (await canvasSample(canvas)).pixels)
    .toBeGreaterThan(0);
});
