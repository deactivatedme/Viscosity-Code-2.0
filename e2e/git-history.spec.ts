// Git history, commit detail, per-file history and merge preview against a local repository.
import { expect } from "@playwright/test";
import { execFile } from "node:child_process";
import { writeFile } from "node:fs/promises";
import { join } from "node:path";
import { promisify } from "node:util";
import { workspaceTest } from "./workspace-fixture";

const runFile = promisify(execFile);
async function git(root: string, ...args: string[]) {
  await runFile("git", ["-C", root, ...args], {
    env: {
      ...process.env,
      GIT_CONFIG_GLOBAL: "/dev/null",
      GIT_CONFIG_SYSTEM: "/dev/null",
    },
  });
}

/** main: Initial, Second. `left` and `right` change the same line of a.txt. */
const test = workspaceTest(async (root) => {
  await git(root, "init", "-b", "main");
  await git(root, "config", "--local", "user.name", "Browser Fixture");
  await git(root, "config", "--local", "user.email", "fixture@example.test");
  await writeFile(join(root, "a.txt"), "one\n");
  await git(root, "add", "-A", "--");
  await git(root, "commit", "-m", "Initial");
  await writeFile(join(root, "b.txt"), "b\n");
  await git(root, "add", "b.txt");
  await git(root, "commit", "-m", "Second");
  for (const side of ["left", "right"]) {
    await git(root, "switch", "-c", side, "main");
    await writeFile(join(root, "a.txt"), `${side}\n`);
    await git(root, "commit", "-am", `Change on ${side}`);
  }
  await git(root, "switch", "main");
});

test("history lists commits, opens a commit's files and previews merges", async ({
  page,
  workspace,
}) => {
  expect(workspace).toBeTruthy();
  await page.keyboard.press("Control+Shift+G");
  const control = page.getByRole("region", { name: "Source Control view" });
  await expect(control).toBeVisible();
  await control.getByRole("button", { name: "Show Git History" }).click();
  const history = page.getByRole("region", { name: "Git History" });
  const commits = history.getByRole("tree", { name: "Commits" });
  await expect(commits.getByRole("treeitem")).toHaveCount(2);
  await expect(commits.getByRole("treeitem").first()).toContainText("Second");

  await commits.getByRole("treeitem", { name: /Second/ }).click();
  const detail = history.getByRole("region", { name: "Commit detail" });
  const files = detail.getByRole("list", { name: "Changed files" });
  await expect(files).toContainText("b.txt");
  await expect(files).not.toContainText("a.txt");
  await commits.getByRole("treeitem", { name: /Initial/ }).click();
  await expect(detail).toContainText(
    "Changed files: Unavailable (first commit)",
  );

  // Merge preview: nothing in the repository changes.
  const preview = history.getByRole("region", { name: "Merge preview" });
  await preview.getByLabel("Merge into ref").fill("left");
  await preview.getByLabel("Merge from ref").fill("right");
  await preview.getByRole("button", { name: "Preview" }).click();
  await expect(
    preview.getByRole("list", { name: "Merge conflicts" }),
  ).toContainText("a.txt");
  await preview.getByLabel("Merge into ref").fill("main");
  await preview.getByRole("button", { name: "Preview" }).click();
  await expect(preview.getByRole("status")).toHaveText("Merges cleanly.");

  const worktrees = history.getByRole("region", { name: "Worktrees" });
  await expect(worktrees).toContainText("main");

  // Per-file history from the commit detail.
  await commits.getByRole("treeitem", { name: /Second/ }).click();
  await files.getByRole("button", { name: "History of b.txt" }).click();
  const fileHistory = page.getByRole("region", { name: "Git History" });
  await expect(
    page.getByRole("heading", { name: "History of b.txt" }),
  ).toBeVisible();
  await expect(
    fileHistory.getByRole("tree", { name: "Commits" }).getByRole("treeitem"),
  ).toHaveCount(1);
});
