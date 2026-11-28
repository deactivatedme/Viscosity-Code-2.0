import { expect } from "@playwright/test";
import type { Page } from "@playwright/test";
import { createHash } from "node:crypto";
import { deflateRawSync } from "node:zlib";
import { mkdir, mkdtemp, writeFile } from "node:fs/promises";
import { join, resolve } from "node:path";
import ink from "../src/design/themes/ink.json" with { type: "json" };
import { cleanupFixture } from "./cleanup";
import { startDaemon, stop } from "./daemon";
import { submitFolderPath, workspaceTest } from "./workspace-fixture";

const test = workspaceTest(async (root) => {
  await writeFile(join(root, "README.md"), "Share fixture");
});
test.use({ permissions: ["clipboard-read", "clipboard-write"] });
function encode(kind: string, name: string, data: unknown) {
  const payload = deflateRawSync(
    JSON.stringify({ v: 1, kind, name, data }),
  ).toString("base64url");
  return `vc1:${kind}:${payload}:${createHash("sha256").update(payload).digest("hex").slice(0, 10)}`;
}
async function settings(page: Page, group: string) {
  await page.keyboard.press("Control+Comma");
  await page
    .getByRole("navigation", { name: "Settings categories" })
    .getByRole("button", { name: group, exact: true })
    .click();
}
async function enterCode(page: Page, code: string) {
  await settings(page, "Share");
  await page.getByRole("button", { name: "Import Share Code…" }).click();
  const input = page.getByRole("dialog", { name: "Import Share Code" });
  await input.getByRole("textbox", { name: "Share code" }).fill(code);
  await input.getByRole("button", { name: "Review", exact: true }).click();
}

test("shares, reviews and imports a theme, a three-item pack and an incomplete crew", async ({
  page,
  workspace,
}) => {
  test.setTimeout(60_000);
  expect(workspace).toBeTruthy();
  await settings(page, "Themes");
  const femboy = page.getByRole("radio", { name: /Femboy Pink/ });
  await femboy
    .locator("../..")
    .getByRole("button", { name: "Copy Share Code" })
    .click();
  await expect(
    page.getByRole("status").filter({ hasText: "Share code copied" }),
  ).toBeVisible();
  const themeCode = await page.evaluate(() => navigator.clipboard.readText());
  expect(themeCode).toMatch(/^vc1:theme:/);
  console.log(`P6 femboy share length: ${themeCode.length}`);

  const dir = await mkdtemp(join(resolve("tmp"), "share-fresh-"));
  let daemon: Awaited<ReturnType<typeof startDaemon>> | undefined;
  try {
    const root = join(dir, "workspace");
    await mkdir(root);
    daemon = await startDaemon(
      root,
      join(dir, "data"),
      resolve("tmp/p6-share-fresh-daemon.log"),
      { HOME: dir, PATH: "/usr/bin:/bin" },
    );
    await page.goto("about:blank");
    await page.goto(
      `/#${new URLSearchParams({ host: daemon.endpoint, token: daemon.token })}`,
    );
    await expect(
      page.getByRole("heading", { name: "Viscosity Code" }),
    ).toBeVisible();
    await page.keyboard.press("Control+O");
    await submitFolderPath(page, root);
    await expect(page.getByRole("tree")).toBeVisible();

    await enterCode(page, themeCode);
    const review = page.getByRole("dialog", { name: "Review Share Code" });
    await expect(review).toContainText("Femboy Pink ♡");
    await page.screenshot({ path: "tmp/shots/p6-share-import.png" });
    await review.getByRole("button", { name: "Import", exact: true }).click();
    await page.getByRole("button", { name: "Keep Both", exact: true }).click();
    await expect(review).toHaveCount(0);
    await settings(page, "Themes");
    const imported = page.getByRole("radio", {
      name: /Femboy Pink ♡ \(imported\)/,
    });
    await imported.click();
    await expect(imported).toBeChecked();

    await enterCode(
      page,
      themeCode.slice(0, -1) + (themeCode.endsWith("0") ? "1" : "0"),
    );
    await expect(page.getByRole("alert")).toContainText("checksum mismatch");
    await page
      .getByRole("dialog", { name: "Import Share Code" })
      .getByRole("button", { name: "Cancel" })
      .click();

    const pack = encode("pack", "Fixture Pack", {
      items: [
        {
          kind: "theme",
          name: "Pack Ink",
          data: { ...ink, id: "pack-ink", name: "Pack Ink" },
        },
        {
          kind: "voice",
          name: "Pack Voice",
          data: {
            schema: "viscosity-voice/1",
            id: "pack-voice",
            name: "Pack Voice",
            strings: { "search.placeholder": "Find" },
          },
        },
        {
          kind: "keybindings",
          name: "Pack Keys",
          data: { "view.toggleSidebar": "Mod+Shift+B" },
        },
      ],
    });
    await enterCode(page, pack);
    await expect(review).toContainText("Pack Ink");
    await expect(review).toContainText("1 bindings");
    await review.getByRole("button", { name: "Import", exact: true }).click();
    await expect(review).toHaveCount(0);
    await settings(page, "Themes");
    await expect(page.getByRole("radio", { name: /Pack Ink/ })).toBeVisible();
    await settings(page, "Keyboard Shortcuts");
    await expect(
      page.getByRole("row", { name: /Toggle Sidebar/ }),
    ).toContainText("Ctrl+Shift+B");
    await settings(page, "Share");
    for (const name of [/Pack Ink/, /Pack Voice/, /Keybinding overrides/]) {
      await page
        .getByRole("region", { name: "Share pack" })
        .getByRole("checkbox", { name })
        .check();
    }
    await page.getByRole("button", { name: "Copy Pack Share Code" }).click();
    await expect
      .poll(
        async () => await page.evaluate(() => navigator.clipboard.readText()),
      )
      .toMatch(/^vc1:pack:/);
    const actualPack = await page.evaluate(() =>
      navigator.clipboard.readText(),
    );
    console.log(`P6 three-item pack share length: ${actualPack.length}`);

    const crew = encode("crew", "Portable Crew", {
      planner: {
        adapter: { kind: "http-api", id: null, provider: "openai" },
        model: null,
        permissionMode: "chat-only",
        instructions: "Review the plan.",
      },
      implementers: [
        {
          adapter: { kind: "native-cli", id: "claude-code", provider: null },
          model: null,
          permissionMode: "acceptEdits",
          instructions: null,
        },
      ],
      reviewer: null,
    });
    await enterCode(page, crew);
    await expect(review).toContainText("needs an agent chosen");
    await expect(review).toContainText("Review the plan.");
    await review.getByRole("button", { name: "Import", exact: true }).click();
    await expect(review).toHaveCount(0);
    await page
      .getByRole("navigation", { name: "Activity" })
      .getByRole("button", { name: "Missions", exact: true })
      .click();
    await page
      .getByRole("button", { name: "New Mission", exact: true })
      .click();
    await page.getByRole("button", { name: "Saved crew", exact: true }).click();
    await expect(
      page.getByRole("option", {
        name: "Portable Crew (incomplete)",
        exact: true,
      }),
    ).toBeVisible();
  } finally {
    const child = daemon?.processHandle;
    await cleanupFixture(
      dir,
      child
        ? [
            {
              label: `stop viscosityd (PID ${child.pid})`,
              run: () => stop(child),
            },
          ]
        : [],
    );
  }
});

test("previews a draft in isolation, checks contrast and applies the custom theme", async ({
  page,
  workspace,
}) => {
  expect(workspace).toBeTruthy();
  await settings(page, "Themes");
  const femboy = page.getByRole("radio", { name: /Femboy Pink ♡/ });
  await femboy.click();
  await expect(femboy).toBeChecked();
  const rootAccent = () =>
    page.evaluate(() =>
      getComputedStyle(document.documentElement)
        .getPropertyValue("--vc-accent")
        .trim(),
    );
  const old = await rootAccent();
  await page
    .getByRole("button", { name: "Open Theme Studio", exact: true })
    .click();
  const studio = page.getByRole("region", {
    name: "Theme Studio",
    exact: true,
  });
  const preview = studio.getByRole("region", { name: "Theme draft preview" });
  await expect(
    page
      .frameLocator('iframe[title="Theme Studio TypeScript"]')
      .locator(".monaco-editor .view-lines"),
  ).toContainText("Viscosity");
  await studio
    .getByRole("textbox", { name: "accent", exact: true })
    .fill("#22aaff");
  await expect
    .poll(() =>
      preview.evaluate((node) =>
        getComputedStyle(node).getPropertyValue("--vc-accent").trim(),
      ),
    )
    .toBe("#22aaff");
  expect(await rootAccent()).toBe(old);
  const fg = studio.getByRole("textbox", { name: "fg-0", exact: true });
  const before = await fg.inputValue();
  await fg.fill(
    await studio
      .getByRole("textbox", { name: "bg-0", exact: true })
      .inputValue(),
  );
  await expect(
    studio.getByLabel("Low contrast fg-0 / bg-0", { exact: true }),
  ).toBeVisible();
  await fg.fill(before);
  await page.screenshot({ path: "tmp/shots/p6-theme-studio.png" });
  await studio.getByRole("button", { name: "Apply", exact: true }).click();
  await expect.poll(rootAccent).toBe("#22aaff");
  await settings(page, "Themes");
  await expect(
    page.getByRole("radio", { name: /Femboy Pink ♡ Draft/ }),
  ).toBeChecked();
});
