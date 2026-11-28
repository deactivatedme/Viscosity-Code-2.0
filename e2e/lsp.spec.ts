import { writeFile, readFile } from "node:fs/promises";
import { join } from "node:path";
import { spawnSync } from "node:child_process";
import { workspaceTest } from "./workspace-fixture";
import { expect } from "@playwright/test";

const installed =
  spawnSync("typescript-language-server", ["--version"]).status === 0;
const test = workspaceTest(async (root) => {
  await writeFile(
    join(root, "tsconfig.json"),
    JSON.stringify({
      compilerOptions: { strict: true, target: "es2022" },
    }),
  );
  await writeFile(join(root, "library.ts"), "export const fruit = 42;\n");
  await writeFile(
    join(root, "entry.ts"),
    "import { fruit } from './library';\nconst wrong: string = fruit;\nconsole.log(wrong, fruit);\n",
  );
});

test.skip(!installed, "typescript-language-server is not installed");

test("reports TypeScript diagnostics, jumps to a definition and renames across files", async ({
  page,
  workspace,
}) => {
  test.setTimeout(45000);
  await page.getByRole("treeitem", { name: /entry\.ts/ }).dblclick();
  await expect(
    page.getByRole("button", { name: /typescript.*ready/i }),
  ).toBeVisible({ timeout: 15000 });
  await page.getByRole("button", { name: "1 errors, 0 warnings" }).click();
  const problems = page.getByRole("region", { name: "Problems panel" });
  await expect(problems.getByText(/not assignable/)).toBeVisible();
  await expect(
    page.locator(".monaco-editor .squiggly-error").first(),
  ).toBeVisible();
  await page.screenshot({ path: "tmp/shots/p6b-problems.png" });
  const lines = page.locator(".monaco-editor .view-lines");
  await lines.click();
  await page.keyboard.press("Control+Home");
  await page.keyboard.press("ArrowDown");
  await page.keyboard.press("Home");
  await page.keyboard.press("Shift+End");
  await page.keyboard.type("const wrong: number = fruit;");
  await expect(problems.getByText("No problems")).toBeVisible();
  await page.keyboard.press("Control+s");
  await expect
    .poll(() => readFile(join(workspace, "entry.ts"), "utf8"))
    .toContain("wrong: number");
  await page.keyboard.press("End");
  await page.keyboard.press("ArrowLeft");
  await page.keyboard.press("ArrowLeft");
  await page.keyboard.press("F12");
  await expect(page.getByRole("tab", { name: "library.ts" })).toHaveAttribute(
    "aria-selected",
    "true",
  );
  await expect(
    page.getByRole("textbox", { name: /Text editor: .*library\.ts/ }),
  ).toBeFocused();
  await page.keyboard.press("F2");
  const prompt = page.getByRole("dialog", { name: "New symbol name" });
  await prompt.getByRole("textbox", { name: "New name" }).fill("harvest");
  await prompt.getByRole("button", { name: "Continue" }).click();
  const confirmation = page.getByRole("dialog", { name: "Rename symbol" });
  await expect(confirmation.getByText(/entry\.ts/)).toBeVisible();
  await expect(confirmation.getByText(/library\.ts/)).toBeVisible();
  await confirmation.getByRole("button", { name: "Apply Rename" }).click();
  await expect
    .poll(() => readFile(join(workspace, "library.ts"), "utf8"))
    .toContain("const harvest");
  await expect
    .poll(() => readFile(join(workspace, "entry.ts"), "utf8"))
    .toContain("import { harvest }");
  await problems.getByRole("tab", { name: "Output" }).click();
  const output = page.getByRole("region", { name: "Output panel" });
  await output.getByRole("button", { name: "Output channel" }).click();
  await output
    .getByRole("option", { name: "typescript-language-server" })
    .click();
  await expect(
    output.getByLabel("typescript-language-server output"),
  ).toBeVisible();
});
