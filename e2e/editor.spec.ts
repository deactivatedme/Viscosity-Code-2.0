import { expectEditorFocus } from "./editor-focus";
import { expect, test as base } from "@playwright/test";
import type { Page } from "@playwright/test";
import { mkdir, mkdtemp, readFile, writeFile } from "node:fs/promises";
import { join, resolve } from "node:path";
import { cleanupFixture } from "./cleanup";
import { startDaemon, stop } from "./daemon";
import { wsConnection } from "../src/host/wsConnection";
import { submitFolderPath } from "./workspace-fixture";

const source = `// Inventory stays ordered by SKU.
type Item = {
  sku: string;
  name: string;
  cents: number;
};

const currency = "USD";
const taxRate = 0.0825;

class Inventory {
  private items: Item[] = [];

  add(item: Item): void {
    this.items.push(item);
  }

  find(sku: string): Item | undefined {
    return this.items.find((item) => item.sku === sku);
  }

  subtotal(): number {
    return this.items.reduce((sum, item) => sum + item.cents, 0);
  }
}

function total(inventory: Inventory): string {
  const cents = Math.round(inventory.subtotal() * (1 + taxRate));
  return new Intl.NumberFormat("en-US", {
    style: "currency",
    currency,
  }).format(cents / 100);
}

// Example stock
const inventory = new Inventory();
inventory.add({ sku: "N-17", name: "Notebook", cents: 1495 });
inventory.add({ sku: "P-03", name: "Pencil", cents: 250 });

export { Inventory, total };
`;

const test = base.extend<{
  root: string;
  disableEditContext: boolean;
  editorFixture: { root: string; endpoint: string; token: string };
}>({
  disableEditContext: [false, { option: true }],
  root: async ({ editorFixture }, provide) => provide(editorFixture.root),
  editorFixture: async ({ page, disableEditContext }, provide, info) => {
    const tmp = resolve("tmp");
    const dir = await mkdtemp(join(tmp, "m2a-e2e-"));
    const root = join(dir, "workspace");
    let daemon: Awaited<ReturnType<typeof startDaemon>> | undefined;
    try {
      await mkdir(root);
      await writeFile(join(root, "README.md"), "# Editor fixture\n");
      await writeFile(join(root, "inventory.ts"), source);
      await writeFile(join(root, "sample.bin"), new Uint8Array([1, 0, 2, 0]));
      daemon = await startDaemon(
        root,
        join(dir, "data"),
        join(tmp, `m2a-daemon-${info.testId}.log`),
      );
      if (disableEditContext)
        await page.addInitScript(() => {
          // Simulate a browser where Monaco cannot use the native API.
          Reflect.deleteProperty(globalThis, "EditContext");
        });
      await page.goto(
        `/#${new URLSearchParams({ host: daemon.endpoint, token: daemon.token })}`,
      );
      await expect(
        page.getByRole("heading", { name: "Viscosity Code" }),
      ).toBeVisible();
      await page.keyboard.press("Control+O");
      await submitFolderPath(page, root);
      await expect(
        page.getByRole("treeitem", { name: "README.md" }),
      ).toBeVisible();
      await provide({ root, endpoint: daemon.endpoint, token: daemon.token });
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

const editor = (page: Page) => page.locator(".monaco-editor .view-lines");
const dirty = (page: Page) => page.locator("[data-dirty]");
const open = (page: Page, name: string) =>
  page.getByRole("treeitem", { name, exact: true }).click();
const disk = (root: string) => readFile(join(root, "README.md"), "utf8");
async function openReadme(page: Page) {
  await open(page, "README.md");
  await expect(editor(page)).toContainText("Editor fixture");
  await expectEditorFocus(page, "README.md");
}
async function typeLine(page: Page, text: string) {
  await page.keyboard.press("Control+End");
  await page.keyboard.insertText(text);
  await expect(dirty(page).first()).toBeVisible();
}
async function causeConflict(page: Page, root: string) {
  await openReadme(page);
  await typeLine(page, "buffer change");
  await writeFile(join(root, "README.md"), "# Disk change\n");
  await expect(page.getByText("This file changed on disk.")).toBeVisible();
}

test("opens, edits and saves a document", async ({ page, root }) => {
  await open(page, "inventory.ts");
  await expect(editor(page)).toContainText("Inventory stays ordered by SKU.");
  await expect(
    page.getByRole("button", { name: "TypeScript", exact: true }),
  ).toBeVisible();
  await expect
    .poll(
      async () =>
        new Set(
          await page
            .locator(".view-line span[class^=mtk]")
            .evaluateAll((nodes) =>
              nodes.slice(0, 150).map((node) => getComputedStyle(node).color),
            ),
        ).size,
    )
    .toBeGreaterThan(3);
  await expect(
    page.locator(".view-line [class*=bracket-highlighting]"),
  ).toHaveCount(0);
  const group = page.getByRole("region", { name: "Editor group 1" });
  const area = await page.getByRole("main").boundingBox();
  expect(area).not.toBeNull();
  await expect
    .poll(async () => (await group.boundingBox())?.width)
    .toBe(area?.width);
  await page.screenshot({ path: "tmp/shots/m2a-editor.png" });

  await openReadme(page);
  await typeLine(page, "saved from editor");
  await page.keyboard.press("Control+S");
  await expect.poll(() => disk(root)).toContain("saved from editor");
  await expect(dirty(page)).toHaveCount(0);
});

for (const native of [true, false]) {
  test.describe(native ? "native EditContext" : "textarea fallback", () => {
    test.use({ disableEditContext: !native });
    test("focuses, types and saves using the browser input path", async ({
      page,
      root,
    }) => {
      await openReadme(page);
      const activeInputMode = () =>
        page.evaluate(() => {
          const focused = document.activeElement as
            (HTMLElement & { editContext?: object }) | null;
          if (focused?.editContext) return "native";
          if (focused instanceof HTMLTextAreaElement && !focused.readOnly)
            return "textarea";
          return focused?.tagName;
        });
      await expect.poll(activeInputMode).toBe(native ? "native" : "textarea");
      await typeLine(page, "saved through actual browser input");
      await page.keyboard.press("Control+S");
      await expect
        .poll(() => disk(root))
        .toContain("saved through actual browser input");
      await expect(dirty(page)).toHaveCount(0);
    });
  });
}

test("reloads a clean document when disk changes", async ({ page, root }) => {
  await openReadme(page);
  await writeFile(join(root, "README.md"), "# Clean external rewrite\n");
  await expect(editor(page)).toContainText("Clean external rewrite");
  await expect(dirty(page)).toHaveCount(0);
});

test("Keep Mine acknowledges the external hash and permits a save", async ({
  page,
  root,
}) => {
  await causeConflict(page, root);
  await page.screenshot({ path: "tmp/shots/m2a-banner.png" });
  await page.getByRole("button", { name: "Keep Mine" }).click();
  await expect(page.getByText("This file changed on disk.")).toHaveCount(0);
  await page.keyboard.press("Control+S");
  await expect.poll(() => disk(root)).toContain("buffer change");
  await expect(dirty(page)).toHaveCount(0);
});

test("saving an unacknowledged conflict offers overwrite", async ({
  page,
  root,
}) => {
  await causeConflict(page, root);
  await page.keyboard.press("Control+S");
  const dialog = page.getByRole("dialog", { name: "File changed on disk" });
  await expect(dialog).toBeVisible();
  await page.screenshot({ path: "tmp/shots/m2a-conflict-dialog.png" });
  await dialog.getByRole("button", { name: "Overwrite" }).click();
  await expect.poll(() => disk(root)).toContain("buffer change");
  await expect(dirty(page)).toHaveCount(0);
});

test("splits right from the palette and shares the text model", async ({
  page,
  root,
}) => {
  await openReadme(page);
  await page.keyboard.press("F1");
  const palette = page.getByRole("combobox", { name: "Type a command" });
  await palette.fill("split");
  await palette.press("Enter");
  await expect(
    page.getByRole("region", { name: "Editor group 2" }),
  ).toBeVisible();
  await expect(editor(page)).toHaveCount(2);
  for (const index of [1, 2]) {
    const group = page.getByRole("region", { name: `Editor group ${index}` });
    await expect
      .poll(async () => (await group.boundingBox())?.width ?? 0)
      .toBeGreaterThan(400);
  }
  await typeLine(page, "shared model");
  await expect(editor(page).nth(0)).toContainText("shared model");
  await expect(editor(page).nth(1)).toContainText("shared model");
  await page.screenshot({ path: "tmp/shots/m2a-split.png" });
  expect(await disk(root)).toBe("# Editor fixture\n");
});

test("restores a dirty buffer without writing the file", async ({
  page,
  root,
  editorFixture: { endpoint, token },
}) => {
  await openReadme(page);
  await typeLine(page, "restore this line");
  const host = wsConnection(endpoint, token);
  try {
    const { workspaces } = await host.call("workspace.recent", { limit: 1 });
    expect(workspaces).toHaveLength(1);
    await expect
      .poll(async () => {
        const { entry } = await host.call("recovery.get", {
          workspaceId: workspaces[0].id,
          path: join(root, "README.md"),
        });
        return entry?.content;
      })
      .toContain("restore this line");
  } finally {
    host.close();
  }
  await page.reload();
  await expect(editor(page)).toContainText("restore this line");
  await expect(dirty(page)).toHaveCount(1);
  await expect(
    page.getByText("Restored unsaved changes in 1 file(s)"),
  ).toBeVisible();
  expect(await disk(root)).toBe("# Editor fixture\n");
});

test("shows the binary-file message", async ({ page, root }) => {
  await open(page, "sample.bin");
  await expect(
    page.getByText("Binary file. Not shown in the text editor."),
  ).toBeVisible();
  expect((await readFile(join(root, "sample.bin"))).length).toBe(4);
});

test("toggles the Explorer from the command palette", async ({
  page,
  root,
}) => {
  await page.keyboard.press("F1");
  const sidebar = page.getByRole("option", { name: /View: Toggle Sidebar/ });
  await expect(sidebar).toBeVisible();
  await page.screenshot({ path: "tmp/shots/m2a-palette.png" });
  await sidebar.click();
  await expect(page.getByRole("tree")).toBeHidden();
  expect(await disk(root)).toContain("Editor fixture");
});
