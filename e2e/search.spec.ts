import { expect } from "@playwright/test";
import { mkdir, readFile, writeFile } from "node:fs/promises";
import { join } from "node:path";
import { workspaceTest } from "./workspace-fixture";

const test = workspaceTest(async (root) => {
  await mkdir(join(root, "notes"));
  await writeFile(join(root, "alpha.ts"), "entry\nNeedle foo12\nneedle\n");
  await writeFile(
    join(root, "notes/beta.md"),
    "# Beta\nneedle foo34\nneedle\n",
  );
  await writeFile(
    join(root, "notes/gamma.txt"),
    "one\ntwo\nneedle\nfoo56\nfifth line\n",
  );
});

test("streams search results, navigates matches, filters and replaces safely", async ({
  page,
  workspace,
}) => {
  await page.keyboard.press("Control+Shift+F");
  const query = page.getByRole("textbox", { name: "Search query" });
  await expect(query).toBeFocused();
  await query.fill("needle");
  await expect(
    page.getByText("5 results in 3 files", { exact: true }),
  ).toBeVisible();
  const results = page.getByRole("tree", { name: "Search results" });
  await results.getByRole("treeitem", { name: /Needle foo12/ }).click();
  await expect(page.getByRole("tab", { name: "alpha.ts" })).toBeVisible();
  await expect(page.getByRole("contentinfo")).toContainText("Ln 2");
  await expect(results).toBeFocused();
  await page.screenshot({ path: "tmp/shots/m4b-search.png" });

  await page.getByRole("button", { name: "Match Case" }).click();
  await expect(
    page.getByText("4 results in 3 files", { exact: true }),
  ).toBeVisible();
  await page.getByRole("button", { name: "Use Regular Expression" }).click();
  await query.fill("foo\\d+");
  await query.press("Enter");
  await expect(
    page.getByText("3 results in 3 files", { exact: true }),
  ).toBeVisible();
  await page
    .getByRole("button", { name: "Files to Include and Exclude" })
    .click();
  await page.getByRole("textbox", { name: "Files to include" }).fill("*.md");
  await expect(
    page.getByText("1 results in 1 files", { exact: true }),
  ).toBeVisible();

  await page.getByRole("textbox", { name: "Files to include" }).fill("");
  await page.getByRole("button", { name: "Use Regular Expression" }).click();
  await query.fill("needle");
  await query.press("Enter");
  await expect(
    page.getByText("4 results in 3 files", { exact: true }),
  ).toBeVisible();
  await page.getByRole("button", { name: "Show Replace" }).click();
  await page
    .getByRole("textbox", { name: "Replace", exact: true })
    .fill("beam");
  await page.getByRole("button", { name: "Replace All" }).click();
  await page
    .getByRole("dialog", { name: "Replace 4 occurrences across 3 files?" })
    .getByRole("button", { name: "Replace", exact: true })
    .click();
  await expect(
    page.getByText("Replaced 4 occurrences in 3 files"),
  ).toBeVisible();
  await expect(page.getByText("No results", { exact: true })).toBeVisible();
  for (const name of ["alpha.ts", "notes/beta.md", "notes/gamma.txt"])
    expect(await readFile(join(workspace, name), "utf8")).toContain("beam");

  await page.getByRole("tab", { name: "alpha.ts" }).click();
  await page.keyboard.press("Control+End");
  await page.keyboard.insertText("unsaved");
  await expect(page.locator("[data-dirty]")).toHaveCount(1);
  await query.fill("beam");
  await expect(
    page.getByText("4 results in 3 files", { exact: true }),
  ).toBeVisible();
  await page.getByRole("button", { name: "Replace All" }).click();
  const blocked = page.getByRole("dialog", {
    name: "Save or revert these files first",
  });
  await expect(blocked).toContainText("alpha.ts");
  await blocked.getByRole("button", { name: "OK" }).click();
  expect(await readFile(join(workspace, "alpha.ts"), "utf8")).not.toContain(
    "unsaved",
  );
});

test("quick open fuzzy-matches files and navigates to a line suffix", async ({
  page,
  workspace,
}) => {
  expect(workspace).toBeTruthy();
  await page.keyboard.press("Control+P");
  const picker = page.getByRole("combobox", { name: "Open a file" });
  await picker.fill("gamm");
  await expect(page.getByRole("option", { name: /gamma.txt/ })).toBeVisible();
  await page.screenshot({ path: "tmp/shots/m4b-quickopen.png" });
  await picker.press("Enter");
  await expect(page.getByRole("tab", { name: "gamma.txt" })).toBeVisible();
  await page.keyboard.press("Control+P");
  await expect(page.getByRole("option", { name: /gamma.txt/ })).toBeVisible();
  await picker.fill("gamma:5");
  await picker.press("Enter");
  await expect(page.getByRole("button", { name: /Ln 5, Col 1/ })).toBeVisible();
});
