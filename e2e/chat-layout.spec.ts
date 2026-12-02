import { expect, test as base } from "@playwright/test";
import type { Locator, Page } from "@playwright/test";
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
/** The greeting block renders its heading only: no mark, logo or image. */
async function expectNoGreetingMark(page: Page) {
  const greeting = chat(page).locator("h1").locator("..");
  await expect(greeting.locator("h1")).toBeVisible();
  await expect(greeting.locator("svg, img, [data-app-mark]")).toHaveCount(0);
  expect(
    await greeting.evaluate(
      (node) => node.firstElementChild?.tagName.toLowerCase() ?? "",
    ),
  ).toBe("h1");
}
async function command(page: Page, title: string) {
  await page.keyboard.press("F1");
  const input = page.locator("dialog[open] input");
  await input.fill(title);
  await input.press("Enter");
}

base(
  "fresh profile starts dark, follows system colors on automatic, local time and Femboy voice",
  async ({ page }) => {
    const temp = await mkdtemp(join(resolve("tmp"), "mono-fresh-"));
    const root = join(temp, "workspace");
    await mkdir(root);
    const daemon = await startDaemon(
      root,
      join(temp, "data"),
      join(resolve("tmp"), "mono-fresh-daemon.log"),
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
      // New profiles start on Mono Dark whatever the system prefers.
      await theme(page, "#0b0b0b");
      const settings = wsConnection(daemon.endpoint, daemon.token);
      try {
        await settings.call("settings.set", {
          scope: "user",
          key: "appearance.theme",
          value: "auto",
        });
      } finally {
        settings.close();
      }
      await theme(page, "#ffffff");
      await expectNoGreetingMark(page);
      await screenshot(page, "mono-light-welcome.png");
      await page.emulateMedia({ colorScheme: "dark" });
      await theme(page, "#0b0b0b");
      await screenshot(page, "mono-dark-welcome.png");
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
      // The mark draws in the theme's primary text colour.
      await expect(brand).toHaveCSS("color", "rgb(74, 18, 48)");
      await expectNoGreetingMark(page);
      await screenshot(page, "mono-femboy-greeting.png");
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
    const code = 'export const accent = "mono";\n';
    await writeFile(join(root, "palette.ts"), code);
    const response =
      "Here is the palette.\n\n```typescript\n" +
      code +
      "```\n\nThe other colors stay on the same scale.";
    const fixture = join(root, "mono-fixture");
    const serialize = (object: object) =>
      JSON.stringify(object).replaceAll("'", "'\"'\"'");
    const init = {
      type: "system",
      subtype: "init",
      session_id: "mono",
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
        value: join(root, "mono-fixture"),
      });
      // Follows the system colours (new profiles start dark).
      await host.call("settings.set", {
        scope: "user",
        key: "appearance.theme",
        value: "auto",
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
  test.setTimeout(120_000);
  await page.emulateMedia({ colorScheme: "light" });
  await clock(page, 9);
  await page.reload();
  await expect(
    chat(page).getByRole("heading", { name: "Good morning" }),
  ).toBeVisible();
  await theme(page, "#ffffff");
  await expectNoGreetingMark(page);
  await screenshot(page, "mono-light-greeting.png");
  await page.emulateMedia({ colorScheme: "dark" });
  await theme(page, "#0b0b0b");
  await screenshot(page, "mono-dark-greeting.png");
  await page.setViewportSize({ width: 1920, height: 1080 });
  await screenshot(page, "mono-dark-greeting-1920.png");
  await page.setViewportSize({ width: 1280, height: 800 });
  // The title bar at 2× for a close look at the chrome.
  const cdp = await page.context().newCDPSession(page);
  try {
    const { data } = await cdp.send("Page.captureScreenshot", {
      format: "png",
      clip: { x: 0, y: 0, width: 1280, height: 120, scale: 2 },
    });
    await writeFile(
      join(shots, "mono-dark-titlebar-zoom.png"),
      Buffer.from(data, "base64"),
    );
  } finally {
    await cdp.detach();
  }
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
  const picker = page.getByRole("menu", { name: "Agent options" });
  await expect(picker).toBeVisible();
  await expect(picker.getByText("Agent", { exact: true })).toBeVisible();
  // The session's agent is a native CLI: its model names are suggestions, not a reported list.
  await expect(
    picker.getByText("Suggested models", { exact: true }),
  ).toBeVisible();
  await expect(picker.getByText("Mode", { exact: true })).toBeVisible();
  await expect(
    picker.getByRole("menuitemradio", { name: /Claude Code \(CLI\)/ }),
  ).toHaveAttribute("aria-checked", "true");
  await expect(
    picker.getByText("Suggested models", { exact: true }),
  ).toBeInViewport();
  await page.waitForTimeout(250);
  await screenshot(page, "mono-dark-agent-picker.png");
  const more = picker.getByRole("button", { name: /More agents/ });
  await expect(more).toHaveAttribute("aria-expanded", "false");
  await more.click();
  await expect(
    picker
      .locator("div")
      .filter({ has: page.getByText("Adapter not installed") })
      .getByRole("button", { name: "Install" })
      .first(),
  ).toBeVisible();
  await expect(composer).toHaveValue("A draft survives choosing an agent");
  await page.keyboard.press("Escape");
  await expect(picker).toBeHidden();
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
  await composer.fill("Can the title bar stay calm?");
  await page.mouse.move(640, 500);
  await page.waitForTimeout(250);
  await screenshot(page, "mono-dark-chat.png");
  await composer.fill("");

  // Context menu on a chat row: the shared menu surface.
  const row = page
    .getByRole("region", { name: "Agents view" })
    .getByRole("button", { name: "Show the palette", exact: true });
  const box = (await row.boundingBox())!;
  await page.mouse.click(box.x + box.width / 2, box.y + box.height / 2, {
    button: "right",
  });
  await expect(page.getByRole("menu")).toBeVisible();
  await page.getByRole("menuitem", { name: "Rename" }).hover();
  await page.waitForTimeout(250);
  await screenshot(page, "mono-dark-context-menu.png");
  await page.keyboard.press("Escape");
  await expect(page.getByRole("menu")).toBeHidden();

  // Title-bar search: files and commands, one palette.
  await page
    .getByRole("banner", { name: "Title bar" })
    .getByRole("button", { name: "Search or run a command" })
    .click();
  const search = page.getByRole("combobox", {
    name: "Search files or run a command",
  });
  await search.fill("pal");
  await expect(page.getByRole("option", { name: /palette\.ts/ })).toBeVisible();
  await page.waitForTimeout(250);
  await screenshot(page, "mono-dark-palette.png");
  await search.press("Escape");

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
  // Column changes animate; read the width once the transition has settled.
  await page.waitForTimeout(400);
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
  const stringToken = chat(page)
    .locator("code[data-highlighted] span")
    .filter({ hasText: /^"mono"$/ })
    .last();
  await expect(stringToken).toHaveCSS("color", "rgb(180, 180, 180)");
  await nav(page).getByRole("button", { name: "Chats", exact: true }).click();
  await page.mouse.move(640, 500);
  await page.waitForTimeout(300);
  await screenshot(page, "mono-dark-workbench.png");
  await page.emulateMedia({ colorScheme: "light" });
  await theme(page, "#ffffff");
  await page.waitForTimeout(300);
  await screenshot(page, "mono-light-workbench.png");
  await page.emulateMedia({ colorScheme: "dark" });
  await theme(page, "#0b0b0b");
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
  await theme(page, "#ffffff");
  await expect(stringToken).toHaveCSS("color", "rgb(85, 85, 85)");
  await page.emulateMedia({ colorScheme: "dark" });
  await theme(page, "#0b0b0b");
  await page.keyboard.press("Control+,");
  await expect(
    bench(page).getByRole("navigation", { name: "Settings categories" }),
  ).toBeVisible();
  await bench(page).getByRole("button", { name: "Maximize workbench" }).click();
  await bench(page)
    .getByRole("navigation", { name: "Settings categories" })
    .getByRole("button", { name: "Appearance", exact: true })
    .click();
  await page.waitForTimeout(300);
  await screenshot(page, "mono-dark-settings.png");
  const density = bench(page).getByRole("button", {
    name: "Density",
    exact: true,
  });
  await density.scrollIntoViewIfNeeded();
  await density.click();
  const options = page.getByRole("listbox", { name: "Density" });
  await expect(options).toBeVisible();
  await expect(
    options.getByRole("option", { name: "Comfortable" }),
  ).toHaveAttribute("aria-selected", "true");
  await page.waitForTimeout(250);
  await screenshot(page, "mono-dark-select-open.png");
  await popoverMotionStrip(page, density);
  await page.keyboard.press("Escape");
  await expect(options).toBeHidden();
  await expect(density).toBeFocused();
  await bench(page).getByRole("button", { name: "Restore workbench" }).click();
  await command(page, "Switch Layout");
  await expect(
    page.getByRole("navigation", { name: "Activity" }),
  ).toBeVisible();
  await expect(page.getByRole("region", { name: "Agent panel" })).toBeVisible();
  await screenshot(page, "mono-dark-ide.png");
});

/** Six frames of the popover opening (0–160ms), driven through the Web Animations API. */
async function popoverMotionStrip(page: Page, trigger: Locator) {
  await page.keyboard.press("Escape");
  await expect(page.getByRole("listbox")).toBeHidden();
  await page.evaluate(() => {
    const observer = new MutationObserver(() => {
      for (const animation of document.getAnimations()) animation.pause();
    });
    observer.observe(document.body, { childList: true, subtree: true });
    (window as Window & { __stopFreeze?: () => void }).__stopFreeze = () =>
      observer.disconnect();
  });
  await trigger.click();
  const surface = page.locator('[role="presentation"][data-state="open"]');
  await expect(surface).toBeAttached();
  const box = (await trigger.boundingBox())!;
  const clip = {
    x: Math.max(0, box.x - 24),
    y: Math.max(0, box.y - 12),
    width: Math.max(box.width, 260) + 48,
    height: 220,
  };
  const frames: string[] = [];
  for (const time of [0, 30, 60, 90, 120, 160]) {
    await page.evaluate((at) => {
      for (const animation of document.getAnimations()) {
        animation.pause();
        animation.currentTime = at;
      }
    }, time);
    frames.push((await page.screenshot({ clip })).toString("base64"));
  }
  await page.evaluate(() => {
    (window as Window & { __stopFreeze?: () => void }).__stopFreeze?.();
    for (const animation of document.getAnimations()) animation.finish();
  });
  const strip = await page.context().newPage();
  try {
    await strip.setViewportSize({
      width: Math.ceil(clip.width) * 6 + 70,
      height: Math.ceil(clip.height) + 44,
    });
    await strip.setContent(
      `<body style="margin:0;background:#2a2a2a;font:12px system-ui;color:#ddd;display:flex;gap:10px;padding:10px">${frames
        .map(
          (data, index) =>
            `<figure style="margin:0"><img style="display:block" src="data:image/png;base64,${data}"><figcaption>${[0, 30, 60, 90, 120, 160][index]} ms</figcaption></figure>`,
        )
        .join("")}</body>`,
    );
    await strip.screenshot({
      path: join(shots, "mono-popover-motion.png"),
      fullPage: true,
    });
  } finally {
    await strip.close();
  }
}
