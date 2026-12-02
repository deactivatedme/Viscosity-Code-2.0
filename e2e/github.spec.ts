// Push through the user's git to a local bare repository used as the remote, and pull
// requests through a STAND-IN gh (crates/vc-host/tests/fixtures/gh): it prints sample JSON and
// makes no request. No real GitHub request is made by this spec.
import { expect } from "@playwright/test";
import type { Page } from "@playwright/test";
import { execFile } from "node:child_process";
import { cp, readFile, writeFile } from "node:fs/promises";
import { dirname, join, resolve } from "node:path";
import { promisify } from "node:util";
import { wsConnection } from "../src/host/wsConnection";
import { workspaceTest } from "./workspace-fixture";

const runFile = promisify(execFile);
async function git(root: string, ...args: string[]) {
  return (
    await runFile("git", ["-C", root, ...args], {
      env: {
        ...process.env,
        GIT_CONFIG_GLOBAL: "/dev/null",
        GIT_CONFIG_SYSTEM: "/dev/null",
        GIT_TERMINAL_PROMPT: "0",
      },
    })
  ).stdout.trim();
}

const standIn = resolve("crates/vc-host/tests/fixtures/gh");

/** A repository on `feature` whose origin is a bare repository holding `main`. */
async function populate(root: string) {
  const remote = join(dirname(root), "remote.git");
  await git(root, "init", "-b", "main");
  await git(root, "config", "--local", "user.name", "Browser Fixture");
  await git(root, "config", "--local", "user.email", "fixture@example.test");
  await writeFile(join(root, "a.txt"), "one\n");
  await git(root, "add", "-A", "--");
  await git(root, "commit", "-m", "Initial");
  await git(dirname(root), "init", "--bare", "-b", "main", remote);
  await git(root, "remote", "add", "origin", remote);
  await git(root, "push", "origin", "main");
  await git(root, "fetch", "origin");
  await git(root, "remote", "set-head", "origin", "main");
  await git(root, "switch", "-c", "feature");
  await writeFile(join(root, "a.txt"), "two\n");
  await git(root, "commit", "-am", "Feature");
  await cp(standIn, join(dirname(root), "gh"), { recursive: true });
}

function withGh(mode: "" | "signed-out" | "missing") {
  return workspaceTest(populate, async ({ endpoint, token, root }) => {
    const bin = join(dirname(root), "gh");
    await writeFile(join(bin, "mode"), mode === "missing" ? "" : mode);
    const connection = wsConnection(endpoint, token);
    try {
      await connection.call("settings.set", {
        scope: "user",
        key: "github.executable",
        value: join(bin, mode === "missing" ? "absent-gh" : "gh"),
      });
    } finally {
      connection.close();
    }
  });
}

const signedIn = withGh("");
const signedOut = withGh("signed-out");
const missing = withGh("missing");

const control = (page: Page) =>
  page.getByRole("region", { name: "Source Control view" });
const panel = (page: Page) =>
  control(page).getByRole("region", { name: "Remote and pull requests" });
async function openControl(page: Page) {
  await page.keyboard.press("Control+Shift+G");
  await expect(control(page)).toBeVisible();
}

signedIn(
  "pushes after confirmation, names the default branch, and creates a pull request with gh",
  async ({ page, workspace }) => {
    const remote = join(dirname(workspace), "remote.git");
    const calls = () =>
      readFile(join(dirname(workspace), "gh", "calls.log"), "utf8");
    await openControl(page);
    const view = panel(page);
    await expect(view).toContainText("origin");
    await expect(view).toContainText("signed in as octocat (github.com)");

    // The stand-in's pull request and its checks as gh groups them.
    await view.getByRole("button", { name: /#42 Add the feature/ }).click();
    const checks = view.getByRole("list", { name: "Checks of #42" });
    await expect(checks).toContainText("PassedCI / build");
    await expect(checks).toContainText("PendingCI / test");
    await expect(checks).toContainText("Failedlint");

    await view.getByRole("button", { name: "Push Current Branch" }).click();
    const ask = page.getByRole("dialog", { name: "Push feature to origin?" });
    await expect(ask).toContainText("never force-pushes");
    await ask.getByRole("button", { name: "Push", exact: true }).click();
    await expect
      .poll(() => git(remote, "rev-parse", "feature").catch(() => ""))
      .toBe(await git(workspace, "rev-parse", "feature"));

    await view.getByRole("button", { name: "Create Pull Request" }).click();
    const form = page.getByRole("dialog", { name: "Create Pull Request" });
    await expect(form.getByLabel("Base branch")).toHaveValue("main");
    await form.getByLabel("Pull request title").fill("Add the feature");
    await form.getByLabel("Pull request description").fill("Body text");
    await form.getByLabel("Create as a draft").check();
    await form.getByRole("button", { name: "Create Pull Request" }).click();
    await expect(form).toBeHidden();
    await expect(
      page.getByText(/Pull request created: https:\/\/github.com/),
    ).toBeVisible();
    expect(await calls()).toContain(
      "pr\ncreate\n--head=feature\n--base=main\n--title=Add the feature\n--body=Body text\n--draft\n--\n",
    );

    // The default branch needs a second confirmation that names it; cancelling sends nothing.
    await git(workspace, "switch", "main");
    await writeFile(join(workspace, "a.txt"), "three\n");
    await git(workspace, "commit", "-am", "On main");
    const before = await git(remote, "rev-parse", "main");
    await control(page)
      .getByRole("button", { name: "Refresh Source Control" })
      .click();
    await expect(page.getByTitle("Switch Git Branch")).toContainText("main");
    await view.getByRole("button", { name: "Push Current Branch" }).click();
    await page
      .getByRole("dialog", { name: "Push main to origin?" })
      .getByRole("button", { name: "Push", exact: true })
      .click();
    const again = page.getByRole("dialog", {
      name: "main is the default branch of origin",
    });
    await expect(
      again.getByRole("button", { name: "Push to main" }),
    ).toBeVisible();
    await again.getByRole("button", { name: "Cancel" }).click();
    await expect(again).toBeHidden();
    expect(await git(remote, "rev-parse", "main")).toBe(before);
  },
);

signedOut(
  "says the GitHub CLI is signed out and how to fix it",
  async ({ page, workspace }) => {
    await openControl(page);
    const view = panel(page);
    await expect(view).toContainText("The GitHub CLI is not signed in.");
    await expect(view).toContainText("gh auth login");
    await expect(
      view.getByRole("button", { name: "Create Pull Request" }),
    ).toBeDisabled();
    // Sign-in state comes from `gh auth status --json hosts`; nothing else was asked.
    const calls = await readFile(
      join(dirname(workspace), "gh", "calls.log"),
      "utf8",
    );
    expect(calls).toContain("auth\nstatus\n--json\nhosts\n--\n");
    expect(calls).not.toContain("pr\n");
  },
);

missing(
  "says the GitHub CLI is missing and how to fix it",
  async ({ page, workspace }) => {
    await openControl(page);
    const view = panel(page);
    await expect(view).toContainText("The GitHub CLI (gh) was not found.");
    await expect(view).toContainText("cli.github.com");
    await expect(
      view.getByRole("button", { name: "Create Pull Request" }),
    ).toBeDisabled();
    // Push still works without gh: it is the user's git.
    await view.getByRole("button", { name: "Push Current Branch" }).click();
    await page
      .getByRole("dialog", { name: "Push feature to origin?" })
      .getByRole("button", { name: "Push", exact: true })
      .click();
    const remote = join(dirname(workspace), "remote.git");
    await expect
      .poll(() => git(remote, "rev-parse", "feature").catch(() => ""))
      .toBe(await git(workspace, "rev-parse", "feature"));
  },
);
