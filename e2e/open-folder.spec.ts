import { expect, test } from "@playwright/test";
import { writeFile } from "node:fs/promises";
import { join } from "node:path";
import { wsConnection } from "../src/host/wsConnection";

function env(name: string) {
  const value = process.env[name];
  if (!value) throw new Error(`Missing Playwright setup value ${name}`);
  return value;
}

test("opens a workspace, watches its files and restores the expanded tree", async ({
  page,
}) => {
  const root = env("M1_WORKSPACE");
  const endpoint = env("M1_ENDPOINT");
  const token = env("M1_TOKEN");
  const hash = new URLSearchParams({ host: endpoint, token });
  await page.goto(`/#${hash}`);
  await expect(
    page.getByRole("heading", { name: "Viscosity Code" }),
  ).toBeVisible();
  await expect(page.getByText("No recent folders")).toBeVisible();
  expect(new URL(page.url()).hash).toBe("");
  await page.screenshot({ path: "tmp/shots/m1-welcome.png" });

  await page.keyboard.press("Control+O");
  const path = page.getByRole("textbox", { name: "Folder path on host" });
  await path.fill(root);
  await path.press("Enter");
  const tree = page.getByRole("tree");
  const src = tree.getByRole("treeitem", { name: "src", exact: true });
  const readme = tree.getByRole("treeitem", { name: "README.md", exact: true });
  const index = tree.getByRole("treeitem", { name: "index.ts", exact: true });
  await expect(src).toBeVisible();
  await expect(readme).toBeVisible();
  await src.focus();
  await page.keyboard.press("ArrowRight");
  await expect(src).toHaveAttribute("aria-expanded", "true");
  await expect(index).toBeVisible();

  await writeFile(join(root, "live.txt"), "Added while watching\n");
  await expect(
    tree.getByRole("treeitem", { name: "live.txt", exact: true }),
  ).toBeVisible();
  const connection = wsConnection(endpoint, token);
  try {
    await expect
      .poll(async () => {
        const { workspaces } = await connection.call("workspace.recent", {});
        return workspaces[0]?.state;
      })
      .toMatchObject({ explorer: { expanded: [join(root, "src")] } });
  } finally {
    connection.close();
  }
  await page.reload();
  await expect(page.getByText("No file open")).toBeVisible();
  await expect(src).toHaveAttribute("aria-expanded", "true");
  await expect(index).toBeVisible();
  await page.screenshot({ path: "tmp/shots/m1-explorer.png" });
});
