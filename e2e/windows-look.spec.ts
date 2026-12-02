import { expect } from "@playwright/test";
import { workspaceTest } from "./workspace-fixture";

const test = workspaceTest(async () => {}, undefined, false, { profile: null });
const cases = [
  {
    name: "logo-greeting-light",
    width: 1280,
    height: 720,
    scale: 1,
    dark: false,
  },
  {
    name: "logo-greeting-dark",
    width: 1280,
    height: 720,
    scale: 1,
    dark: true,
  },
  { name: "logo-sidebar", width: 1280, height: 720, scale: 2, dark: false },
  { name: "scale-125", width: 1536, height: 864, scale: 1.25, dark: false },
  { name: "scale-150", width: 1280, height: 720, scale: 1.5, dark: true },
  {
    name: "review-mono-dark-720",
    width: 1280,
    height: 720,
    scale: 1,
    dark: true,
  },
] as const;
for (const { name, width, height, scale, dark } of cases) {
  test.describe(name, () => {
    test.use({
      viewport: { width, height },
      deviceScaleFactor: scale,
      colorScheme: dark ? "dark" : "light",
    });
    test("captures the default greeting and title-bar mark", async ({
      page,
      workspace,
    }) => {
      expect(workspace).toBeTruthy();
      // The greeting has no mark; the mark lives in the title bar.
      const greeting = page
        .getByRole("heading", { name: /^Good / })
        .locator("..");
      await expect(greeting).toBeVisible();
      await expect(greeting.locator("svg, img, [data-app-mark]")).toHaveCount(
        0,
      );
      const bar = page.getByRole("banner", { name: "Title bar" });
      await expect(bar.locator("[data-app-mark]")).toBeVisible();
      // A new profile starts on Mono Dark whatever the system colour scheme.
      await expect(page.locator("html")).toHaveAttribute(
        "data-theme-type",
        "dark",
      );
      await page.evaluate(() => document.fonts.ready.then(() => true));
      if (name === "logo-sidebar")
        await bar
          .getByText("Viscosity Code", { exact: true })
          .locator("..")
          .screenshot({ path: `tmp/shots/${name}.png` });
      else await page.screenshot({ path: `tmp/shots/${name}.png` });
    });
  });
}
