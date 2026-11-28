import { createHash, randomBytes } from "node:crypto";
import { expect, test as base } from "@playwright/test";
import type { Locator, Page } from "@playwright/test";
import { chmod, mkdir, mkdtemp, writeFile } from "node:fs/promises";
import { join, resolve } from "node:path";
import { cleanupFixture } from "./cleanup";
import { startDaemon, stop } from "./daemon";
import { wsConnection } from "../src/host/wsConnection";
import { submitFolderPath } from "./workspace-fixture";

interface Fixture {
  root: string;
  endpoint: string;
  token: string;
  initiallySized: boolean;
}
const test = base.extend<{ terminalFixture: Fixture }>({
  terminalFixture: async ({ page }, provide, info) => {
    const tmp = resolve("tmp");
    const dir = await mkdtemp(join(tmp, "m3-e2e-"));
    const root = join(dir, "workspace");
    let daemon: Awaited<ReturnType<typeof startDaemon>> | undefined;
    try {
      await mkdir(join(root, "src"), { recursive: true });
      await writeFile(
        join(root, "index.ts"),
        [
          "// Inventory shown alongside terminal output.",
          'const currency = "USD";',
          "const taxRate = 0.0825;",
          "",
          "class Inventory {",
          "  constructor(readonly subtotal: number) {}",
          "}",
          "",
          "function total(inventory: Inventory): string {",
          "  return (inventory.subtotal * (1 + taxRate)).toFixed(2);",
          "}",
          "",
          "export { currency, Inventory, total };",
          "",
        ].join("\n"),
      );
      await writeFile(join(root, "build.sh"), "#!/bin/sh\nprintf 'ready\\n'\n");
      await chmod(join(root, "build.sh"), 0o755);
      daemon = await startDaemon(
        root,
        join(dir, "data"),
        join(tmp, `m3-daemon-${info.testId}.log`),
        {
          SHELL: "/bin/sh",
          HOME: dir,
          PS1: "vc $ ",
        },
      );
      const { endpoint, token } = daemon;
      let initiallySized = false;
      page.on("websocket", (socket) => {
        if (socket.url() !== endpoint) return;
        const resizeRequests = new Set<number>();
        socket.on("framesent", ({ payload }) => {
          if (initiallySized || typeof payload !== "string") return;
          const request = JSON.parse(payload) as {
            method?: string;
            id?: number;
          };
          if (request.method === "pty.resize" && request.id !== undefined)
            resizeRequests.add(request.id);
        });
        socket.on("framereceived", ({ payload }) => {
          if (initiallySized || typeof payload !== "string") return;
          const reply = JSON.parse(payload) as { id?: number; ok?: boolean };
          if (
            reply.ok &&
            reply.id !== undefined &&
            resizeRequests.has(reply.id)
          )
            initiallySized = true;
        });
      });
      await page.goto(`/#${new URLSearchParams({ host: endpoint, token })}`);
      await expect(
        page.getByRole("heading", { name: "Viscosity Code" }),
      ).toBeVisible();
      await page.getByRole("button", { name: /^Open Folder/ }).click();
      await submitFolderPath(page, root);
      await expect(
        page.getByRole("treeitem", { name: "index.ts" }),
      ).toBeVisible();
      await provide({
        root,
        endpoint,
        token,
        get initiallySized() {
          return initiallySized;
        },
      });
    } finally {
      const child = daemon?.processHandle;
      await cleanupFixture(dir, [
        { label: "close page", run: () => page.close() },
        ...(child
          ? [
              {
                label: `stop viscosityd (PID ${child.pid})`,
                run: () => stop(child),
              },
            ]
          : []),
      ]);
    }
  },
});

const panel = (page: Page) =>
  page.getByRole("region", { name: "Terminal panel" });
const pane = (page: Page, index = 1) =>
  panel(page).getByRole("region", {
    name: `Terminal pane ${index}`,
    exact: true,
  });
const input = (terminal: Locator) => terminal.locator(".xterm-helper-textarea");
const rows = (terminal: Locator) => terminal.locator(".xterm-rows > div");
const output = async (terminal: Locator) =>
  (await rows(terminal).allTextContents()).join("\n").replaceAll("\u00a0", " ");

async function openTerminal(page: Page) {
  await page.keyboard.press("Control+Backquote");
  await expect(panel(page)).toBeVisible();
  const terminal = pane(page);
  await expect(input(terminal)).toBeFocused();
  await expect.poll(() => output(terminal)).toContain("vc $");
  return terminal;
}

async function sendLine(page: Page, line: string) {
  // Keyboard events exercise xterm's normal key handler and PTY input path.
  await page.keyboard.type(line, { delay: 0 });
  await page.keyboard.press("Enter");
}

test("opens the panel, renders a real shell, and runs commands", async ({
  page,
  terminalFixture,
}) => {
  expect(terminalFixture.root).toBeTruthy();
  await page.getByRole("treeitem", { name: "index.ts" }).click();
  await expect(page.locator(".monaco-editor .view-lines")).toContainText(
    "Inventory shown alongside",
  );
  const terminal = await openTerminal(page);
  await sendLine(page, "echo vc-$((40+2))");
  await expect.poll(() => output(terminal)).toContain("vc-42");
  await sendLine(page, "ls --color=always -la");
  await expect.poll(() => output(terminal)).toMatch(/-rwx[^\n]*build\.sh/);
  await page.screenshot({ path: "tmp/shots/m3-terminal.png" });
});

test("interactive stdin reaches the running shell command", async ({
  page,
  terminalFixture,
}) => {
  expect(terminalFixture.root).toBeTruthy();
  const terminal = await openTerminal(page);
  await sendLine(page, `IFS= read -r x; printf '%s' "$x" | sha256sum`);
  const payload = randomBytes(100).toString("hex");
  const expected = createHash("sha256").update(payload).digest("hex");
  await sendLine(page, payload);
  await expect.poll(() => output(terminal)).toContain(expected);
});

test("Ctrl+C interrupts a foreground process through the PTY", async ({
  page,
  terminalFixture,
}) => {
  expect(terminalFixture.root).toBeTruthy();
  const terminal = await openTerminal(page);
  await sendLine(page, "sleep 100");
  await expect.poll(() => output(terminal)).toContain("sleep 100");
  await page.keyboard.press("Control+C");
  await expect
    .poll(async () => (await output(terminal)).match(/vc \$/g)?.length ?? 0)
    .toBeGreaterThan(1);
  await sendLine(page, "echo after-int");
  await expect.poll(() => output(terminal)).toMatch(/\nafter-int(?:\s|$)/);
});

test("dragging the panel taller increases the PTY rows", async ({
  page,
  terminalFixture,
}) => {
  expect(terminalFixture.root).toBeTruthy();
  const terminal = await openTerminal(page);
  // The spawn response has a default 80×24 size. Wait for FitAddon to
  // measure the rendered terminal and for the host to apply its resize.
  await expect.poll(() => terminalFixture.initiallySized).toBe(true);
  const size = () =>
    output(terminal).then((text) =>
      [...text.matchAll(/^\s*(\d+)\s+\d+\s*$/gm)].map((match) =>
        Number(match[1]),
      ),
    );
  await sendLine(page, "stty size");
  await expect.poll(size).toHaveLength(1);
  const [initialRows] = await size();
  const splitter = await page
    .getByRole("separator", { name: "Resize terminal panel" })
    .boundingBox();
  if (!splitter) throw new Error("Terminal panel splitter is absent");
  const x = splitter.x + splitter.width / 2;
  const y = splitter.y + splitter.height / 2;
  await page.mouse.move(x, y);
  await page.mouse.down();
  await page.mouse.move(x, y - 150, { steps: 5 });
  await page.mouse.up();
  await input(terminal).focus();
  // FitAddon and the PTY resize are asynchronous. Poll the actual kernel size.
  await expect
    .poll(async () => {
      await sendLine(page, "stty size");
      return (await size()).at(-1) ?? 0;
    })
    .toBeGreaterThan(initialRows);
});

test("leaves the pane visible and marks a nonzero process exit", async ({
  page,
  terminalFixture,
}) => {
  expect(terminalFixture.root).toBeTruthy();
  const terminal = await openTerminal(page);
  await sendLine(page, "exit 3");
  await expect
    .poll(() => output(terminal))
    .toContain("[process exited with code 3]");
  await expect(
    panel(page).getByRole("tablist", { name: "Terminals" }).getByRole("tab"),
  ).toContainText("· 3");
  await page.screenshot({ path: "tmp/shots/m3-exited.png" });
});

test("split creates two panes with independent shell processes", async ({
  page,
  terminalFixture,
}) => {
  expect(terminalFixture.root).toBeTruthy();
  const left = await openTerminal(page);
  await sendLine(page, "echo pid-$$");
  const pid = async (terminal: Locator) =>
    (await output(terminal)).match(/\npid-(\d+)/)?.[1] ?? "";
  await expect.poll(() => pid(left)).not.toBe("");
  await panel(page).getByRole("button", { name: "Split Terminal" }).click();
  const right = pane(page, 2);
  await expect(input(right)).toBeFocused();
  await expect.poll(() => output(right)).toContain("vc $");
  await sendLine(page, "echo pid-$$");
  await expect.poll(() => pid(right)).not.toBe("");
  expect(await pid(right)).not.toBe(await pid(left));
  await page.screenshot({ path: "tmp/shots/m3-split.png" });
});

test("reattaches and replays scrollback across reload", async ({
  page,
  terminalFixture,
}) => {
  const terminal = await openTerminal(page);
  await sendLine(page, "echo keep-me-123");
  await expect.poll(() => output(terminal)).toMatch(/\nkeep-me-123(?:\s|$)/);
  const connection = wsConnection(
    terminalFixture.endpoint,
    terminalFixture.token,
  );
  try {
    await expect
      .poll(
        async () =>
          (await connection.call("workspace.recent", {})).workspaces[0]?.state,
      )
      .toMatchObject({
        terminal: {
          layout: { tabs: [{ panes: [{ ptyId: expect.any(String) }] }] },
        },
      });
  } finally {
    connection.close();
  }
  await page.reload();
  await expect(panel(page)).toBeVisible();
  await expect.poll(() => output(terminal)).toMatch(/\nkeep-me-123(?:\s|$)/);
  await input(terminal).focus();
  await sendLine(page, "echo again");
  await expect.poll(() => output(terminal)).toMatch(/\nagain(?:\s|$)/);
});

test("killing the last terminal removes its tab and hides the panel", async ({
  page,
  terminalFixture,
}) => {
  expect(terminalFixture.root).toBeTruthy();
  await openTerminal(page);
  await panel(page).getByRole("button", { name: "Kill Terminal" }).click();
  await expect(panel(page)).toBeHidden();
  await page.keyboard.press("Control+J");
  await expect(panel(page)).toBeVisible();
  await expect(
    panel(page).getByRole("tablist", { name: "Terminals" }).getByRole("tab"),
  ).toHaveCount(0);
});

test("Ctrl+P stays with the terminal while Ctrl+Shift+P opens the palette", async ({
  page,
  terminalFixture,
}) => {
  expect(terminalFixture.root).toBeTruthy();
  const terminal = await openTerminal(page);
  await page.keyboard.press("Control+P");
  await expect(input(terminal)).toBeFocused();
  await expect(
    page.getByRole("combobox", { name: "Type a command" }),
  ).toHaveCount(0);
  await page.keyboard.press("Control+Shift+P");
  await expect(
    page.getByRole("combobox", { name: "Type a command" }),
  ).toBeFocused();
});
