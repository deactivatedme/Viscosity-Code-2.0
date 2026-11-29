import { expect, test as base } from "@playwright/test";
import type { Page } from "@playwright/test";
import { chmod, mkdir, mkdtemp, readFile, writeFile } from "node:fs/promises";
import { join, resolve } from "node:path";
import { cleanupFixture } from "./cleanup";
import { startDaemon, stop } from "./daemon";
import { workspaceTest } from "./workspace-fixture";
import { wsConnection } from "../src/host/wsConnection";

const shots = resolve("tmp/shots");
const chat = (page: Page) =>
  page.getByRole("region", { name: "Chat", exact: true });
const nav = (page: Page) => page.getByRole("navigation", { name: "Views" });
const bench = (page: Page) => page.getByRole("main", { name: "Workbench" });
const theme = (page: Page, expected: string) =>
  expect
    .poll(() =>
      page.evaluate(() =>
        getComputedStyle(document.documentElement)
          .getPropertyValue("--vc-bg-0")
          .trim(),
      ),
    )
    .toBe(expected);
const clock = (page: Page, hour: number) =>
  page.clock.setFixedTime(new Date(2026, 10, 28, hour));
const screenshot = (page: Page, file: string) =>
  page.screenshot({ path: join(shots, file) });
async function command(page: Page, title: string) {
  await page.keyboard.press("F1");
  const input = page.locator("dialog[open] input");
  await input.fill(title);
  await input.press("Enter");
}

base(
  "fresh profile follows system colors, local time and Femboy voice",
  async ({ page }) => {
    const temp = await mkdtemp(join(resolve("tmp"), "clay-fresh-"));
    const root = join(temp, "workspace");
    await mkdir(root);
    const daemon = await startDaemon(
      root,
      join(temp, "data"),
      join(resolve("tmp"), "clay-fresh-daemon.log"),
      { HOME: temp },
      [],
      null,
    );
    try {
      await page.emulateMedia({ colorScheme: "light" });
      await clock(page, 9);
      await page.goto(
        `/#${new URLSearchParams({ host: daemon.endpoint, token: daemon.token })}`,
      );
      await expect(
        chat(page).getByRole("heading", { name: "Good morning" }),
      ).toBeVisible();
      await expect(chat(page)).toContainText(
        "Open a folder to start working with an agent.",
      );
      await expect(
        nav(page).getByRole("button", { name: "Chats", exact: true }),
      ).toBeVisible();
      await theme(page, "#faf9f5");
      await screenshot(page, "clay-greeting-light.png");
      await page.setViewportSize({ width: 1600, height: 1000 });
      await screenshot(page, "clay-greeting-1600.png");
      await page.setViewportSize({ width: 1280, height: 800 });
      await page.emulateMedia({ colorScheme: "dark" });
      await theme(page, "#262624");
      await screenshot(page, "clay-greeting-dark.png");
      await clock(page, 14);
      await page.reload();
      await expect(
        chat(page).getByRole("heading", { name: "Good afternoon" }),
      ).toBeVisible();
      await clock(page, 21);
      await page.reload();
      await expect(
        chat(page).getByRole("heading", { name: "Good evening" }),
      ).toBeVisible();
      await clock(page, 14);
      await command(page, "Toggle Femboy Mode");
      await expect(
        chat(page).getByRole("heading", { name: "Haiii~ good afternoon ♡" }),
      ).toBeVisible();
      const brand = page
        .getByText("Viscosity Code", { exact: true })
        .locator("..")
        .locator(':scope > svg[viewBox="92 108 328 304"]');
      await expect(brand).toHaveCSS("color", "rgb(255, 79, 154)");
      await expect(chat(page).locator('img[src="/logo.svg"]')).toHaveAttribute(
        "width",
        "44",
      );
      await screenshot(page, "clay-femboy-chat.png");
      await screenshot(page, "logo-femboy.png");
      await page.setViewportSize({ width: 704, height: 700 });
      await clock(page, 9);
      await page.reload();
      const welcome = chat(page);
      const longGreeting = welcome.getByRole("heading", {
        name: /what are we making today/,
      });
      await expect(longGreeting).toBeVisible();
      await page.evaluate(() => document.fonts.ready.then(() => true));
      expect(
        await longGreeting.evaluate((node) => {
          const bounds = node.getBoundingClientRect();
          const column = node
            .closest('[aria-label="Chat"]')!
            .getBoundingClientRect();
          return (
            bounds.left > column.left &&
            bounds.right < column.right &&
            node.scrollWidth <= node.clientWidth + 1
          );
        }),
      ).toBe(true);
    } finally {
      await cleanupFixture(temp, [
        { label: "close page", run: () => page.close() },
        {
          label: `stop viscosityd (PID ${daemon.processHandle.pid})`,
          run: () => stop(daemon.processHandle),
        },
      ]);
    }
  },
);

const test = workspaceTest(
  async (root) => {
    const code = 'export const accent = "clay";\n';
    await writeFile(join(root, "palette.ts"), code);
    const response =
      "Here is the palette.\n\n```typescript\n" +
      code +
      "```\n\nThe other colors stay on the same scale.";
    const fixture = join(root, "clay-fixture");
    const serialize = (object: object) =>
      JSON.stringify(object).replaceAll("'", "'\"'\"'");
    const init = {
      type: "system",
      subtype: "init",
      session_id: "clay",
      model: "fixture",
    };
    const use = {
      type: "assistant",
      message: {
        id: "tool",
        content: [
          {
            type: "tool_use",
            id: "inspect",
            name: "Read",
            input: { file_path: "palette.ts" },
          },
        ],
      },
    };
    const tool = {
      type: "user",
      message: {
        content: [
          { type: "tool_result", tool_use_id: "inspect", content: code },
        ],
      },
    };
    const delta = {
      type: "stream_event",
      event: {
        type: "content_block_delta",
        index: 0,
        delta: { type: "text_delta", text: "Here is" },
      },
    };
    const start = {
      type: "stream_event",
      event: { type: "message_start", message: { id: "answer" } },
    };
    const final = {
      type: "assistant",
      message: { id: "answer", content: [{ type: "text", text: response }] },
    };
    const usage = {
      type: "result",
      is_error: false,
      stop_reason: "end_turn",
      usage: { input_tokens: 17, output_tokens: 9 },
    };
    await writeFile(
      fixture,
      `#!/bin/sh
if [ "$1" = "--version" ]; then echo '2.1.332 (fixture)'; exit 0; fi
if [ "$1" = "auth" ]; then printf '{"loggedIn":true,"subscriptionType":"test"}\\n'; exit 0; fi
prompt=$(cat)
case "$prompt" in
  *"Thanks. Show the TypeScript again."*) gate=second ;;
  *) gate=first ;;
esac
printf '%s\\n' '${serialize(init)}' '${serialize(use)}' '${serialize(tool)}'
printf '%s\\n' '${serialize(start)}' '${serialize(delta)}'
while [ ! -f ".reply-$gate" ]; do sleep 0.02; done
printf '%s\\n' '${serialize(final)}' '${serialize(usage)}'
`,
    );
    await chmod(fixture, 0o755);
  },
  async ({ endpoint, token, root }) => {
    const host = wsConnection(endpoint, token);
    try {
      await host.call("settings.set", {
        scope: "user",
        key: "agents.claude.executable",
        value: join(root, "clay-fixture"),
      });
    } finally {
      host.close();
    }
  },
  false,
  { profile: null },
);

test("chat streams with serif replies and opens, resizes and restores the workbench", async ({
  page,
  workspace,
}) => {
  test.setTimeout(65000);
  await page.emulateMedia({ colorScheme: "light" });
  await clock(page, 9);
  await page.reload();
  await expect(
    chat(page).getByRole("heading", { name: "Good morning" }),
  ).toBeVisible();
  await theme(page, "#faf9f5");
  await screenshot(page, "clay-greeting-light.png");
  await page.setViewportSize({ width: 1600, height: 1000 });
  await screenshot(page, "clay-greeting-1600.png");
  await page.setViewportSize({ width: 1280, height: 800 });
  await page.emulateMedia({ colorScheme: "dark" });
  await theme(page, "#262624");
  await screenshot(page, "clay-greeting-dark.png");
  await page.emulateMedia({ colorScheme: "light" });
  await theme(page, "#faf9f5");
  await expect(bench(page)).toBeHidden();
  await nav(page).getByRole("button", { name: "Search", exact: true }).click();
  await expect(
    nav(page).getByRole("button", { name: "Search", exact: true }),
  ).toHaveAttribute("aria-pressed", "true");
  await nav(page).getByRole("button", { name: "Chats", exact: true }).click();
  await page.getByRole("button", { name: "Chat options" }).click();
  const menu = page.getByRole("menu");
  await expect(
    menu.getByRole("menuitem", { name: "Agent Timeline" }),
  ).toBeVisible();
  await menu
    .getByRole("menuitemcheckbox", { name: "Show mission sessions" })
    .click();
  await page.getByRole("button", { name: "Chat options" }).click();
  await expect(
    menu.getByRole("menuitemcheckbox", { name: "Show mission sessions" }),
  ).toBeChecked();
  await page.keyboard.press("Escape");
  const composer = chat(page).getByRole("textbox", {
    name: "How can I help you today?",
  });
  await composer.fill("A draft survives choosing an agent");
  await chat(page)
    .getByRole("button", { name: /· Default/ })
    .click();
  await expect(chat(page).getByLabel("Agent options")).toBeVisible();
  await expect(composer).toHaveValue("A draft survives choosing an agent");
  await page.keyboard.press("Escape");
  await page.getByRole("button", { name: "New chat", exact: true }).click();
  await expect(composer).toHaveValue("");
  await expect(
    page.getByRole("button", { name: "New Chat", pressed: true }),
  ).toBeVisible();
  await composer.fill("Show the palette");
  await composer.press("Enter");
  await expect(
    chat(page).getByRole("button", { name: "Stop", exact: true }),
  ).toBeVisible();
  const message = chat(page).getByText("Show the palette", { exact: true });
  await expect(message).toBeVisible();
  const bubble = message.locator("..");
  await expect(bubble).toHaveCSS("align-self", "end");
  const restoreMessage = bubble.getByRole("button", {
    name: "Restore files to before this message…",
  });
  await expect(restoreMessage).toHaveCSS("opacity", "0");
  await bubble.focus();
  await expect(restoreMessage).toHaveCSS("opacity", "1");
  await expect(chat(page).getByText("Here is", { exact: true })).toBeVisible();
  const answer = chat(page)
    .getByRole("article", { name: "Assistant message" })
    .last();
  await expect(answer).toHaveCSS("font-family", /Source Serif/);
  await writeFile(join(workspace, ".reply-first"), "");
  await expect(answer).toContainText("same scale");
  await expect(
    chat(page).getByRole("button", { name: "Copy code" }),
  ).toBeVisible();
  await expect(
    chat(page).getByRole("button", { name: "Stop", exact: true }),
  ).toBeHidden();
  await composer.fill("Thanks. Show the TypeScript again.");
  await composer.press("Enter");
  await expect(
    chat(page).getByRole("button", { name: "Stop", exact: true }),
  ).toBeVisible();
  await writeFile(join(workspace, ".reply-second"), "");
  await expect(
    chat(page).getByRole("button", { name: "Stop", exact: true }),
  ).toBeHidden();
  await screenshot(page, "clay-conversation.png");

  await nav(page).getByRole("button", { name: "Files", exact: true }).click();
  await page.getByRole("treeitem", { name: /palette.ts/ }).dblclick();
  const editor = bench(page).locator(".monaco-editor .view-lines");
  await expect(editor).toContainText("accent");
  await editor.click();
  await page.keyboard.press("Control+End");
  await page.keyboard.type("// Saved from chat");
  await page.keyboard.press("Control+s");
  await expect
    .poll(() => readFile(join(workspace, "palette.ts"), "utf8"))
    .toContain("// Saved from chat");
  const workbenchWidth = async () => (await bench(page).boundingBox())!.width;
  const initialWidth = await workbenchWidth();
  await page
    .getByRole("separator", { name: "Resize workbench" })
    .press("ArrowRight");
  await expect.poll(workbenchWidth).toBeLessThan(initialWidth);
  const resizedWidth = await workbenchWidth();
  await bench(page).getByRole("button", { name: "Maximize workbench" }).click();
  await expect(chat(page)).toBeHidden();
  await bench(page).getByRole("button", { name: "Restore workbench" }).click();
  await expect(chat(page)).toBeVisible();
  await page.keyboard.press("Control+Alt+b");
  await expect(bench(page)).toBeHidden();
  await page.keyboard.press("Control+Alt+b");
  await expect(editor).toContainText("Saved from chat");
  await bench(page)
    .getByRole("button", { name: "Close palette.ts", exact: true })
    .click();
  await expect(bench(page)).toBeHidden();
  await page.keyboard.press("Control+`");
  await expect(
    bench(page).getByRole("region", { name: "Terminal panel" }),
  ).toBeVisible();

  await page.getByRole("treeitem", { name: /palette.ts/ }).dblclick();
  await expect(editor).toContainText("accent");
  await page.emulateMedia({ colorScheme: "dark" });
  await theme(page, "#262624");
  const stringToken = chat(page)
    .locator("code[data-highlighted] span")
    .filter({ hasText: /^"clay"$/ })
    .last();
  await expect(stringToken).toHaveCSS("color", "rgb(168, 199, 154)");
  await screenshot(page, "clay-workbench.png");
  await bench(page).getByRole("button", { name: "Maximize workbench" }).click();
  await expect(chat(page)).toBeHidden();
  await expect
    .poll(() => page.locator("[data-workbench]").getAttribute("data-maximized"))
    .toBe("true");
  await page.reload();
  await expect(
    bench(page).getByRole("button", { name: "Restore workbench" }),
  ).toBeVisible();
  await expect(editor).toContainText("Saved from chat");
  await bench(page).getByRole("button", { name: "Restore workbench" }).click();
  await expect(chat(page)).toBeVisible();
  await expect.poll(workbenchWidth).toBe(resizedWidth);
  await page.emulateMedia({ colorScheme: "light" });
  await theme(page, "#faf9f5");
  await expect(stringToken).toHaveCSS("color", "rgb(79, 127, 82)");
  await page.keyboard.press("Control+,");
  await expect(
    bench(page).getByRole("navigation", { name: "Settings categories" }),
  ).toBeVisible();
  await screenshot(page, "clay-settings.png");
  await command(page, "Switch Layout");
  await expect(
    page.getByRole("navigation", { name: "Activity" }),
  ).toBeVisible();
  await expect(page.getByRole("region", { name: "Agent panel" })).toBeVisible();
  await screenshot(page, "clay-ide.png");
});
