import { expect } from "@playwright/test";
import type { Page } from "@playwright/test";
import { execFile } from "node:child_process";
import { mkdir, readFile, writeFile } from "node:fs/promises";
import { join } from "node:path";
import { promisify } from "node:util";
import { openSettings, token } from "./background-fixture";
import { workspaceTest } from "./workspace-fixture";

const exec = promisify(execFile);
async function git(root: string, ...args: string[]) {
  return (
    await exec("git", ["-C", root, ...args], {
      env: {
        ...process.env,
        GIT_CONFIG_GLOBAL: "/dev/null",
        GIT_CONFIG_SYSTEM: "/dev/null",
        GIT_TERMINAL_PROMPT: "0",
      },
    })
  ).stdout.trim();
}

const tested = workspaceTest(async (root) => {
  await git(root, "init", "-b", "main");
  await git(root, "config", "--local", "user.name", "Browser Fixture");
  await git(root, "config", "--local", "user.email", "fixture@example.test");
  await mkdir(join(root, "src"));
  await writeFile(join(root, "src", "tracked.txt"), "original line\n");
  await writeFile(join(root, "keep.txt"), "keep original\n");
  await git(root, "add", "-A", "--");
  await git(root, "commit", "-m", "Initial fixture");
});
const plain = workspaceTest(async (root) => {
  await writeFile(join(root, "file.txt"), "not a repository\n");
});

const control = (page: Page) =>
  page.getByRole("region", { name: "Source Control view" });
async function openControl(page: Page) {
  await page.keyboard.press("Control+Shift+G");
  await expect(control(page)).toBeVisible();
}
const rail = (page: Page) =>
  page.getByRole("button", { name: "Source Control", exact: true });

tested(
  "badges changes, edits a working-tree diff, stages and commits",
  async ({ page, workspace }) => {
    await writeFile(join(workspace, "src", "tracked.txt"), "modified line\n");
    await writeFile(join(workspace, "untracked.txt"), "untracked line\n");
    await openControl(page);
    const view = control(page);
    const changes = view.getByRole("region", { name: "Changes", exact: true });
    const row = changes.getByRole("button", { name: /tracked.txt/ });
    await expect(row).toBeVisible();
    await expect(
      view.getByRole("region", { name: "Untracked", exact: true }),
    ).toContainText("untracked.txt");
    await expect(rail(page).getByLabel("2 changed files")).toBeVisible();
    await row.click();
    await expect(
      page.getByRole("tab", { name: "tracked.txt (Working Tree)" }),
    ).toBeVisible();
    const original = page.locator(
      ".monaco-diff-editor .editor.original .view-lines",
    );
    const modified = page.locator(
      ".monaco-diff-editor .editor.modified .view-lines",
    );
    await expect(original).toContainText("original line");
    await expect(modified).toContainText("modified line");
    await modified.click();
    await page.keyboard.press("Control+End");
    await page.keyboard.insertText("edited in diff");
    await page.keyboard.press("Control+S");
    await expect
      .poll(() => readFile(join(workspace, "src", "tracked.txt"), "utf8"))
      .toContain("edited in diff");

    await row.focus();
    await page.keyboard.press("Space");
    const staged = view.getByRole("region", {
      name: "Staged Changes",
      exact: true,
    });
    await expect(staged).toContainText("tracked.txt");
    await expect(changes).toHaveCount(0);
    await view
      .getByRole("region", { name: "Untracked", exact: true })
      .getByRole("button", { name: "Stage All" })
      .click();
    await expect(staged).toContainText("untracked.txt");
    await view
      .getByRole("textbox", { name: "Commit message" })
      .fill("Commit from Source Control");
    await view.getByRole("button", { name: "Commit", exact: true }).click();
    await expect(view.getByText("No changes.")).toBeVisible();
    await expect(rail(page).getByLabel(/changed files/)).toHaveCount(0);
    expect(await git(workspace, "log", "-1", "--format=%s")).toBe(
      "Commit from Source Control",
    );
  },
);

tested(
  "keeps Monaco clean through diff layout, theme and tab changes",
  async ({ page, workspace }) => {
    const errors: string[] = [];
    page.on("pageerror", (error) => errors.push(error.message));
    page.on("console", (message) => {
      if (message.type() === "error") errors.push(message.text());
    });
    await writeFile(join(workspace, "keep.txt"), "modified line\n");
    await openControl(page);
    await control(page)
      .getByRole("region", { name: "Changes", exact: true })
      .getByRole("button", { name: /keep.txt/ })
      .click();
    const diff = page.locator(
      '.monaco-diff-editor .editor.modified .view-lines[role="presentation"]',
    );
    await expect(diff).toContainText("modified line");

    await page.keyboard.press("F1");
    const palette = page.locator("dialog[open] input");
    await palette.fill("Switch Layout");
    await palette.press("Enter");
    await expect(page.getByRole("navigation", { name: "Views" })).toBeVisible();
    await expect(diff).toContainText("modified line");

    await openSettings(page, "Themes");
    await page.getByRole("radio", { name: /Viscosity Paper/ }).click();
    await expect.poll(() => token(page, "--vc-bg-0")).toBe("#ffffff");

    const tab = page.getByRole("tab", { name: "keep.txt (Working Tree)" });
    await tab.click();
    await expect(diff).toContainText("modified line");
    await page
      .getByRole("button", {
        name: "Close keep.txt (Working Tree)",
        exact: true,
      })
      .click();
    await expect(tab).toHaveCount(0);
    await page.evaluate(
      () =>
        new Promise<void>((resolve) =>
          requestAnimationFrame(() => requestAnimationFrame(() => resolve())),
        ),
    );
    expect(errors).toEqual([]);
  },
);

tested(
  "refreshes from disk, opens the branch pick and discards after confirmation",
  async ({ page, workspace }) => {
    await openControl(page);
    const view = control(page);
    await expect(view.getByText("No changes.")).toBeVisible();
    await writeFile(join(workspace, "keep.txt"), "outside edit\n");
    const row = view
      .getByRole("region", { name: "Changes", exact: true })
      .getByRole("button", { name: "keep.txt" });
    await expect(row).toBeVisible();
    await page.getByRole("button", { name: "⎇ main *", exact: true }).click();
    const picker = page.getByRole("dialog", { name: "Switch Git Branch" });
    await expect(picker.getByText("Current", { exact: true })).toBeVisible();
    await page.screenshot({ path: "tmp/shots/p5a-branch-pick.png" });
    await picker.getByRole("option", { name: /Create new branch/ }).click();
    const create = page.getByRole("dialog", { name: "Create Git Branch" });
    await create.getByRole("textbox", { name: "Branch name" }).fill("new-work");
    await create.getByRole("button", { name: "Create Branch" }).click();
    await expect(
      page.getByRole("button", { name: "⎇ new-work *", exact: true }),
    ).toBeVisible();
    expect(await git(workspace, "branch", "--show-current")).toBe("new-work");

    await row.click({ button: "right" });
    await page.getByRole("menuitem", { name: "Discard Changes" }).click();
    await page
      .getByRole("dialog", { name: /Discard changes to/ })
      .getByRole("button", { name: "Discard Changes" })
      .click();
    await expect(view.getByText("No changes.")).toBeVisible();
    expect(await readFile(join(workspace, "keep.txt"), "utf8")).toBe(
      "keep original\n",
    );
  },
);

tested(
  "shows every section and an open diff together",
  async ({ page, workspace }) => {
    const conflict = join(workspace, "conflicted.txt");
    await writeFile(conflict, "base\n");
    await git(workspace, "add", "--", "conflicted.txt");
    await git(workspace, "commit", "-m", "Add conflict fixture");
    await git(workspace, "switch", "-c", "side");
    await writeFile(conflict, "side\n");
    await git(workspace, "commit", "-am", "Their change");
    await git(workspace, "switch", "main");
    await writeFile(conflict, "main\n");
    await git(workspace, "commit", "-am", "Our change");
    await expect(git(workspace, "merge", "side")).rejects.toThrow();
    await writeFile(
      join(workspace, "src", "tracked.txt"),
      "working-tree change\n",
    );
    await writeFile(join(workspace, "keep.txt"), "index change\n");
    await git(workspace, "add", "--", "keep.txt");
    await writeFile(join(workspace, "untracked.txt"), "ready to stage\n");
    await openControl(page);
    const view = control(page);
    for (const section of [
      "Merge Conflicts",
      "Staged Changes",
      "Changes",
      "Untracked",
    ])
      await expect(
        view.getByRole("region", { name: section, exact: true }),
      ).toBeVisible();
    await view
      .getByRole("button", { name: /tracked.txt/ })
      .first()
      .click();
    await expect(
      page.locator(".monaco-diff-editor .editor.modified .view-lines"),
    ).toContainText("working-tree change");
    await page.screenshot({ path: "tmp/shots/p5a-source-control.png" });
  },
);

plain(
  "shows the non-repository message and no badge",
  async ({ page, workspace }) => {
    expect(await readFile(join(workspace, "file.txt"), "utf8")).toContain(
      "not a repository",
    );
    await openControl(page);
    await expect(
      control(page).getByText("This folder is not a Git repository."),
    ).toBeVisible();
    await expect(rail(page).getByLabel(/changed files/)).toHaveCount(0);
  },
);
