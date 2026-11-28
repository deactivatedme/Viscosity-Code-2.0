import { expect } from "@playwright/test";
import type { Page } from "@playwright/test";
import { chmod, readdir, readFile, writeFile } from "node:fs/promises";
import { join } from "node:path";
import { pathToFileURL } from "node:url";
import { workspaceTest } from "./workspace-fixture";
import { wsConnection } from "../src/host/wsConnection";

const test = workspaceTest(
  async (root) => {
    await writeFile(join(root, "README.md"), "Replay fixture");
    const mock = join(root, "claude-fixture");
    const lines = [
      { type: "system", subtype: "init", session_id: "replay-fixture" },
      {
        type: "assistant",
        message: {
          id: "before",
          content: [
            {
              type: "tool_use",
              id: "edit",
              name: "Edit",
              input: { file_path: "demo.ts" },
            },
          ],
        },
      },
      {
        type: "user",
        message: {
          content: [
            {
              type: "tool_result",
              tool_use_id: "edit",
              content: "Updated demo.ts",
            },
          ],
        },
        tool_use_result: {
          filePath: "demo.ts",
          type: "update",
          structuredPatch: [
            {
              oldStart: 1,
              oldLines: 1,
              newStart: 1,
              newLines: 1,
              lines: ["-old line", "+new replay diff"],
            },
          ],
        },
      },
      {
        type: "assistant",
        message: {
          id: "after",
          content: [{ type: "text", text: "Visible replay assistant reply." }],
        },
      },
      {
        type: "result",
        subtype: "success",
        is_error: false,
        total_cost_usd: 0.001,
        usage: { input_tokens: 7, output_tokens: 3 },
      },
    ].map((line) => JSON.stringify(line));
    await writeFile(
      mock,
      `#!/bin/sh
if [ "$1" = "--version" ]; then printf '2.1.0 (fixture)\\n'; exit 0; fi
if [ "$1" = "auth" ]; then printf '{"loggedIn":true,"authMethod":"fixture"}\\n'; exit 0; fi
cat > /dev/null
printf '%s\\n' ${lines.map((line) => "'" + line + "'").join(" ")}
`,
    );
    await chmod(mock, 0o755);
  },
  async ({ root, token, endpoint }) => {
    const host = wsConnection(endpoint, token);
    try {
      await host.call("settings.set", {
        scope: "user",
        key: "agents.claude.executable",
        value: join(root, "claude-fixture"),
      });
    } finally {
      host.close();
    }
  },
  false,
  { env: { PATH: "/usr/bin:/bin" } },
);
test.use({ permissions: ["notifications"] });

const pane = (page: Page) => page.getByRole("region", { name: "Agent panel" });
async function agent(page: Page) {
  const rail = page
    .getByRole("navigation", { name: "Activity" })
    .getByRole("button", { name: "Agents", exact: true });
  if ((await rail.getAttribute("aria-pressed")) !== "true") await rail.click();
  await page
    .getByRole("region", { name: "Agents view" })
    .getByRole("button", { name: "New Chat", exact: true })
    .click();
}
async function turn(page: Page, text: string) {
  const input = pane(page).getByRole("textbox", { name: "Message the agent" });
  const message = pane(page).getByText("Visible replay assistant reply.", {
    exact: true,
  });
  const before = await message.count();
  await input.fill(text);
  await input.press("Enter");
  await expect(message).toHaveCount(before + 1);
  await expect(message.last()).toBeVisible();
  await expect(
    pane(page).getByRole("button", { name: "Stop", exact: true }),
  ).toHaveCount(0);
}

test("exports an offline replay and writes a PNG from recorded activity", async ({
  page,
  workspace,
  context,
}) => {
  await agent(page);
  await turn(page, "Create sample activity.");
  await pane(page)
    .getByRole("button", { name: "Agent session options" })
    .click();
  await page
    .getByRole("menuitem", { name: "Export Replay (HTML)…", exact: true })
    .click();
  const replay = page.getByRole("dialog", { name: "Export Replay" });
  await expect(
    replay.getByRole("checkbox", { name: "Redact likely secrets" }),
  ).toBeChecked();
  await replay
    .getByRole("button", { name: "Export HTML", exact: true })
    .click();
  await expect(replay).toHaveCount(0);
  const file = (await readdir(workspace)).find((name) =>
    /^agent-replay-.*\.html$/.test(name),
  );
  expect(file).toBeTruthy();
  const viewing = await context.newPage();
  const requests: string[] = [];
  viewing.on("request", (request) => {
    if (/^(?:https?|wss?):/i.test(request.url())) requests.push(request.url());
  });
  await viewing.goto(pathToFileURL(join(workspace, file!)).href);
  await viewing
    .getByRole("slider", { name: "Timeline" })
    .evaluate((element: HTMLInputElement) => {
      element.value = element.max;
      element.dispatchEvent(new Event("input", { bubbles: true }));
    });
  await expect(
    viewing.getByText("Visible replay assistant reply.", { exact: true }),
  ).toBeVisible();
  await expect(
    viewing.getByText("+new replay diff", { exact: true }),
  ).toBeVisible();
  expect(requests).toEqual([]);
  await viewing.close();

  await page.keyboard.press("Control+Alt+B");
  await page.keyboard.press("Control+Shift+P");
  await page.keyboard.type("My Viscosity Card");
  await page.keyboard.press("Enter");
  const card = page.getByRole("region", { name: "My Viscosity Card" });
  await expect(
    card.locator("canvas[width='1200'][height='630']"),
  ).toBeVisible();
  await page.screenshot({ path: "tmp/shots/p6-stats-card.png" });
  await card.getByRole("button", { name: "Save PNG to Workspace" }).click();
  await expect
    .poll(
      async () =>
        await readFile(join(workspace, "viscosity-card.png"))
          .then((bytes) => bytes.subarray(0, 8).toString("hex"))
          .catch(() => ""),
    )
    .toBe("89504e470d0a1a0a");
});

type InstrumentedWindow = Window & {
  notices: { title: string; body: string }[];
  fixtureFocused: boolean;
};
async function notificationSettings(page: Page) {
  await page.keyboard.press("Control+Comma");
  await page
    .getByRole("navigation", { name: "Settings categories" })
    .getByRole("button", { name: "Notifications", exact: true })
    .click();
  return page.getByRole("switch", { name: "Notifications", exact: true });
}

test("notifies a background turn and suppresses focused or disabled notifications", async ({
  page,
  workspace,
}) => {
  expect(workspace).toBeTruthy();
  await page.evaluate(() => {
    const host = window as unknown as InstrumentedWindow;
    host.notices = [];
    host.fixtureFocused = true;
    document.hasFocus = () => host.fixtureFocused;
    Object.defineProperty(document, "hidden", {
      configurable: true,
      get: () => !host.fixtureFocused,
    });
    Object.defineProperty(window, "Notification", {
      configurable: true,
      value: class {
        static permission = "granted";
        static requestPermission() {
          return Promise.resolve("granted");
        }
        constructor(title: string, options: { body: string }) {
          host.notices.push({ title, body: options.body });
        }
        close() {}
      },
    });
  });
  const toggle = await notificationSettings(page);
  await toggle.click();
  await expect(toggle).toHaveAttribute("aria-checked", "true");
  await agent(page);
  const focus = (focused: boolean) =>
    page.evaluate((value) => {
      (window as unknown as InstrumentedWindow).fixtureFocused = value;
      document.dispatchEvent(new Event("visibilitychange"));
    }, focused);
  const notices = () =>
    page.evaluate(() => (window as unknown as InstrumentedWindow).notices);
  await focus(false);
  await turn(page, "Background turn.");
  await expect
    .poll(async () => await notices())
    .toEqual([{ title: "Background turn.", body: "Finished" }]);
  await focus(true);
  await turn(page, "Focused turn.");
  expect(await notices()).toHaveLength(1);
  const off = await notificationSettings(page);
  await off.click();
  await expect(off).toHaveAttribute("aria-checked", "false");
  await focus(false);
  await turn(page, "Disabled turn.");
  expect(await notices()).toHaveLength(1);
});
