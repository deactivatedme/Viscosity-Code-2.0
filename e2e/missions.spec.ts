import { expect } from "@playwright/test";
import { chooseOption } from "./select";
import type { Page } from "@playwright/test";
import { execFile } from "node:child_process";
import { chmod, mkdir, readFile, writeFile } from "node:fs/promises";
import { join, resolve } from "node:path";
import { promisify } from "node:util";
import { wsConnection } from "../src/host/wsConnection";
import { workspaceTest } from "./workspace-fixture";

const exec = promisify(execFile);
async function git(root: string, ...args: string[]) {
  return (await exec("git", ["-C", root, ...args])).stdout.trim();
}
type Scenario = Record<string, unknown>;
function missionFixture(
  reviewChanges = false,
  options: Scenario | ((root: string) => Scenario) = {},
) {
  return workspaceTest(
    async (root) => {
      const scenario = typeof options === "function" ? options(root) : options;
      const single =
        reviewChanges || "failAs" in scenario || "hold" in scenario;
      await git(root, "init", "-b", "main");
      await git(root, "config", "--local", "user.name", "Mission Fixture");
      await git(
        root,
        "config",
        "--local",
        "user.email",
        "fixture@example.test",
      );
      await git(root, "config", "--local", "commit.gpgsign", "false");
      await writeFile(join(root, "README.md"), "Base repository\n");
      await writeFile(
        join(root, "mission-fixture.json"),
        JSON.stringify({
          ...scenario,
          reviewChanges,
          tasks: [
            {
              key: "t1",
              title: "Create first result",
              description: "Write one.txt",
              files: ["one.txt"],
              dependsOn: [],
            },
            ...(single
              ? []
              : [
                  {
                    key: "t2",
                    title: "Create second result",
                    description: "Write two.txt",
                    files: ["two.txt"],
                    dependsOn: ["t1"],
                  },
                ]),
          ],
        }),
      );
      await git(root, "add", "-A", "--");
      await git(root, "commit", "-m", "Fixture");
      if (typeof scenario.markerDir === "string")
        await mkdir(scenario.markerDir, { recursive: true });
    },
    async ({ endpoint, token, root }) => {
      const path = join(root, ".git", "claude-fixture");
      await writeFile(
        path,
        await readFile(
          resolve("crates/vc-host/tests/fixtures/mission-agent.py"),
        ),
      );
      await chmod(path, 0o755);
      // The same stand-in named codex-* speaks the Codex CLI's stream.
      const codex = join(root, ".git", "codex-fixture");
      await writeFile(codex, await readFile(path));
      await chmod(codex, 0o755);
      const host = wsConnection(endpoint, token);
      try {
        await host.call("settings.set", {
          scope: "user",
          key: "agents.claude.executable",
          value: path,
        });
        await host.call("settings.set", {
          scope: "user",
          key: "agents.codex.executable",
          value: codex,
        });
      } finally {
        host.close();
      }
    },
  );
}
const test = missionFixture();
const reviewTest = missionFixture(true);
const failingTest = missionFixture(false, { failAs: { t1: "claude" } });
// t1's agent waits for a marker that never comes, until its turn is stopped.
const heldTest = missionFixture(false, (root) => ({
  hold: ["t1"],
  markerDir: join(root, ".git", "mission-markers"),
}));
const nonRepo = workspaceTest(async (root) => {
  await writeFile(join(root, "README.md"), "No repository here\n");
});
async function openForm(page: Page) {
  await page
    .getByRole("navigation", { name: "Activity" })
    .getByRole("button", { name: "Missions", exact: true })
    .click();
  await page
    .getByRole("region", { name: "Missions view" })
    .getByRole("button", { name: "New Mission" })
    .click();
  await expect(
    page.getByRole("heading", { name: "New Mission" }),
  ).toBeVisible();
}
async function start(page: Page, goal: string) {
  await page.getByRole("textbox", { name: "Goal", exact: true }).fill(goal);
  await page
    .getByRole("button", { name: "Start Mission", exact: true })
    .click();
  await expect(
    page.getByRole("heading", { name: goal, exact: true }),
  ).toBeVisible();
  await expect(page.getByRole("region", { name: "Mission plan" })).toBeVisible({
    timeout: 20000,
  });
}
const detail = (page: Page) =>
  page.getByRole("region", { name: "Selected task detail" });
const node = (page: Page, key: string) =>
  page.locator(`button[data-key="${key}"]`);

const attentionToast = (page: Page, text: string) =>
  page
    .getByRole("status")
    .filter({ hasText: text })
    .and(page.locator('[data-kind="attention"]'));

async function themeColor(page: Page, token: string) {
  return page.evaluate((name) => {
    const probe = document.createElement("span");
    probe.style.color = `var(${name})`;
    document.body.appendChild(probe);
    const color = getComputedStyle(probe).color;
    probe.remove();
    return color;
  }, token);
}

test("edits a plan, approves gated merges, and keeps an isolated integration branch", async ({
  page,
  workspace,
}) => {
  const head = await git(workspace, "rev-parse", "HEAD");
  const index = await readFile(join(workspace, ".git", "index"));
  await openForm(page);
  await page
    .getByRole("textbox", { name: "Validation command" })
    .fill("node --version");
  await page.getByRole("switch", { name: "Reviewer", exact: true }).click();
  await page
    .getByRole("textbox", { name: "Goal", exact: true })
    .fill("Ship the fixture changes");
  await expect(
    page.getByRole("button", { name: "Start Mission", exact: true }),
  ).toBeEnabled();
  await page.screenshot({ path: "tmp/shots/p5b-mission-new.png" });
  await start(page, "Ship the fixture changes");
  const planNotice = attentionToast(
    page,
    "Ship the fixture changes is ready for plan approval.",
  );
  await expect(planNotice).toBeVisible();
  await expect(planNotice).toHaveCSS(
    "color",
    await themeColor(page, "--vc-fg-0"),
  );
  await expect(planNotice).toHaveCSS("border-left-width", "2px");
  await expect(planNotice).toHaveCSS(
    "border-left-color",
    await themeColor(page, "--vc-warn"),
  );
  await expect(
    page.getByText("Awaiting plan approval", { exact: true }),
  ).toHaveCSS("color", await themeColor(page, "--vc-warn"));
  await page
    .getByRole("textbox", { name: "Task 1 title" })
    .fill("Create the first result");
  await page.screenshot({ path: "tmp/shots/p5b-mission-plan.png" });
  await page.getByRole("button", { name: "Approve Plan", exact: true }).click();
  await expect(planNotice).toHaveCount(0);
  await expect(node(page, "t1")).toContainText("Create the first result");
  const approve = detail(page).getByRole("button", {
    name: "Approve Merge",
    exact: true,
  });
  await expect(approve).toBeVisible({ timeout: 12000 });
  const taskNotice = attentionToast(
    page,
    "Create the first result needs your attention.",
  );
  await expect(taskNotice).toBeVisible();
  await expect(page.getByText("Running", { exact: true })).toHaveCSS(
    "color",
    await themeColor(page, "--vc-accent"),
  );
  await expect(node(page, "t1").locator("[data-task-status]")).toHaveCSS(
    "color",
    await themeColor(page, "--vc-warn"),
  );
  await expect(node(page, "t2").locator("[data-task-status]")).toHaveCSS(
    "color",
    await themeColor(page, "--vc-fg-2"),
  );
  await expect(
    detail(page).getByRole("heading", { name: "Validation" }),
  ).toBeVisible();
  await expect(
    detail(page).getByRole("heading", { name: "Review" }),
  ).toBeVisible();
  await expect(
    detail(page).getByRole("button", { name: "one.txt", exact: false }),
  ).toBeVisible();
  await page.screenshot({ path: "tmp/shots/p5b-mission-board.png" });
  await detail(page).getByText("Context Passport", { exact: true }).click();
  await expect(
    detail(page).getByRole("article", { name: "Rendered passport" }),
  ).toBeVisible();
  await page.screenshot({ path: "tmp/shots/p5b-passport.png" });
  await detail(page).getByText("Context Passport", { exact: true }).click();
  await detail(page)
    .getByRole("button", { name: "one.txt", exact: false })
    .click();
  await expect(
    page.getByRole("tab", { name: /^one\.txt \([0-9a-f]{7}\)$/ }),
  ).toBeVisible();
  await expect(
    page.locator(".monaco-diff-editor .editor.modified .view-lines"),
  ).toContainText("first content t1");
  await page
    .getByRole("tab", { name: "Ship the fixture changes", exact: true })
    .click();
  await approve.click();
  await expect(node(page, "t1")).toContainText("Merged");
  await expect(taskNotice).toHaveCount(0);
  await expect(node(page, "t1").locator("[data-task-status]")).toHaveCSS(
    "color",
    await themeColor(page, "--vc-ok"),
  );
  await node(page, "t2").click();
  await expect(approve).toBeVisible({ timeout: 12000 });
  await approve.click();
  await expect(page.getByText("Completed", { exact: true })).toHaveCSS(
    "color",
    await themeColor(page, "--vc-ok"),
  );
  await page.getByText("Finish ▾", { exact: true }).click();
  await page.getByRole("button", { name: "Keep branch", exact: true }).click();
  await expect(
    page.getByText("Finished · Keep branch", { exact: true }),
  ).toBeVisible();
  const branch = (
    await git(
      workspace,
      "branch",
      "--list",
      "--format=%(refname:short)",
      "viscosity/m-*",
    )
  )
    .split("\n")
    .find((name) => /^viscosity\/m-[0-9a-f]{8}$/.test(name));
  expect(branch).toBeTruthy();
  expect(await git(workspace, "show", `${branch}:one.txt`)).toBe(
    "first content t1",
  );
  expect(await git(workspace, "show", `${branch}:two.txt`)).toBe(
    "first content t2",
  );
  expect(await git(workspace, "rev-parse", "HEAD")).toBe(head);
  expect(await readFile(join(workspace, ".git", "index"))).toEqual(index);
});

reviewTest(
  "shows requested changes, runs another round, and merges",
  async ({ page, workspace }) => {
    await openForm(page);
    await page.getByRole("switch", { name: "Reviewer", exact: true }).click();
    await start(page, "Improve the review fixture");
    await page
      .getByRole("button", { name: "Approve Plan", exact: true })
      .click();
    const timeline = detail(page)
      .locator("details")
      .filter({ has: page.getByText("Step timeline", { exact: true }) });
    await timeline.getByText("Step timeline", { exact: true }).click();
    await expect(
      timeline.getByText("Reviewer requested changes.", { exact: true }),
    ).toBeVisible({ timeout: 12000 });
    await expect(timeline.getByText(/Use revised content/)).toBeVisible();
    const approve = detail(page).getByRole("button", {
      name: "Approve Merge",
      exact: true,
    });
    await expect(approve).toBeVisible({ timeout: 12000 });
    await approve.click();
    await expect(page.getByText("Completed", { exact: true })).toBeVisible();
    expect(await git(workspace, "status", "--porcelain")).toBe("");
  },
);

nonRepo(
  "shows the repository precondition and keeps Start Mission disabled",
  async ({ page, workspace }) => {
    expect(await readFile(join(workspace, "README.md"), "utf8")).toContain(
      "No repository",
    );
    await openForm(page);
    await expect(
      page.getByRole("region", { name: "Mission requirements" }),
    ).toContainText("This folder is not a Git repository.");
    await expect(
      page.getByRole("button", { name: "Start Mission", exact: true }),
    ).toBeDisabled();
  },
);

test("creates a workflow and starts a mission with its substituted goal", async ({
  page,
  workspace,
}) => {
  expect(workspace).toBeTruthy();
  await page.keyboard.press("Control+Shift+p");
  await page.locator("dialog[open] input").fill("Open Workflows");
  await page.getByRole("option", { name: /Open Workflows/ }).click();
  const workflows = page.getByRole("region", { name: "Workflows" });
  await workflows
    .getByRole("button", { name: "New Workflow", exact: true })
    .click();
  const draft = workflows.getByRole("form", { name: "Workflow editor" });
  await draft
    .getByRole("textbox", { name: "Workflow name" })
    .fill("Feature workflow");
  await draft
    .getByRole("textbox", { name: "Goal template" })
    .fill("Implement {{feature}}");
  await draft.getByRole("button", { name: "Add Variable" }).click();
  await draft.getByRole("textbox", { name: "Variable name 1" }).fill("feature");
  await draft
    .getByRole("textbox", { name: "Variable label 1" })
    .fill("Feature");
  await chooseOption(draft.getByLabel("Planner adapter"), "Claude Code (CLI)");
  await chooseOption(
    draft.getByLabel("Implementer 1 adapter"),
    "Claude Code (CLI)",
  );
  await draft.getByRole("button", { name: "Save Workflow" }).click();
  await workflows
    .getByRole("article", { name: "Feature workflow" })
    .getByRole("button", { name: "Run", exact: true })
    .click();
  const run = page.getByRole("dialog", { name: "Run Feature workflow" });
  await run
    .getByRole("textbox", { name: "Feature", exact: true })
    .fill("tab navigation");
  await run.getByRole("button", { name: "Start Mission", exact: true }).click();
  await expect(
    page.getByRole("heading", {
      name: "Implement tab navigation",
      exact: true,
    }),
  ).toBeVisible();
  await expect(page.getByRole("region", { name: "Mission plan" })).toBeVisible({
    timeout: 20000,
  });
});

test("runs tasks written by the user without a planner and shows their contract", async ({
  page,
  workspace,
}) => {
  await openForm(page);
  await page
    .getByRole("textbox", { name: "Goal", exact: true })
    .fill("Write the first result myself");
  await page
    .getByRole("switch", { name: "Write tasks myself", exact: true })
    .click();
  const tasks = page.getByRole("region", { name: "Mission tasks" });
  await expect(
    page.getByRole("button", { name: "Planner adapter" }),
  ).toHaveCount(0);
  await tasks
    .getByRole("textbox", { name: "Task 1 title" })
    .fill("Create first result");
  await tasks
    .getByRole("textbox", { name: "Task 1 description" })
    .fill("Write one.txt");
  await tasks.getByText("Task 1 details", { exact: true }).click();
  await tasks.getByRole("textbox", { name: "Task 1 scope" }).fill("one.txt");
  await tasks
    .getByRole("textbox", { name: "Task 1 acceptance" })
    .fill("one.txt names the task");
  await page
    .getByRole("button", { name: "Start Mission", exact: true })
    .click();
  await expect(
    page.getByRole("heading", {
      name: "Write the first result myself",
      exact: true,
    }),
  ).toBeVisible();
  // No planner turn: the written task is the plan, waiting for approval.
  await expect(
    page.getByRole("region", { name: "Mission plan" }),
  ).toBeVisible();
  await expect(
    page.getByRole("button", { name: "Open Planner Conversation" }),
  ).toHaveCount(0);
  await page.getByRole("button", { name: "Approve Plan", exact: true }).click();
  const approve = detail(page).getByRole("button", {
    name: "Approve Merge",
    exact: true,
  });
  await expect(approve).toBeVisible({ timeout: 12000 });
  const contract = detail(page).getByRole("definition");
  await expect(
    contract.filter({ hasText: "one.txt names the task" }),
  ).toHaveCount(1);
  await expect(
    detail(page).getByRole("term").filter({ hasText: "Scope" }),
  ).toBeVisible();
  // The merge waits in the review queue too.
  await expect(
    page
      .getByRole("region", { name: "Waiting on you" })
      .getByRole("button", { name: /Merge approval/ }),
  ).toBeVisible();
  await page.screenshot({ path: "tmp/shots/3b-direct-assignment.png" });
  await approve.click();
  await expect(page.getByText("Completed", { exact: true })).toBeVisible();
  await page.getByText("Finish ▾", { exact: true }).click();
  await page.getByRole("button", { name: "Keep branch", exact: true }).click();
  const branch = (
    await git(
      workspace,
      "branch",
      "--list",
      "--format=%(refname:short)",
      "viscosity/m-*",
    )
  )
    .split("\n")
    .find((name) => /^viscosity\/m-[0-9a-f]{8}$/.test(name));
  expect(await git(workspace, "show", `${branch}:one.txt`)).toBe(
    "first content t1",
  );
});

failingTest(
  "reassigns a failed task to another agent that continues in its worktree",
  async ({ page, workspace }) => {
    await openForm(page);
    await start(page, "Recover the failing task");
    await page
      .getByRole("button", { name: "Approve Plan", exact: true })
      .click();
    await expect(detail(page).getByRole("alert")).toContainText(
      "claude stand-in failed on t1",
      { timeout: 12000 },
    );
    await detail(page)
      .getByRole("button", { name: "Reassign…", exact: true })
      .click();
    const dialog = page.getByRole("dialog", { name: "Reassign Task" });
    await chooseOption(dialog.getByLabel("New agent adapter"), "Codex (CLI)");
    await dialog
      .getByRole("textbox", { name: "Reason" })
      .fill("Claude Code failed on this task");
    await page.screenshot({ path: "tmp/shots/3b-reassign.png" });
    await dialog
      .getByRole("button", { name: "Reassign Task", exact: true })
      .click();
    await expect(dialog).toHaveCount(0);
    const approve = detail(page).getByRole("button", {
      name: "Approve Merge",
      exact: true,
    });
    await expect(approve).toBeVisible({ timeout: 12000 });
    await expect(
      detail(page).getByRole("button", { name: "Open Earlier Conversation 1" }),
    ).toBeVisible();
    const timeline = detail(page)
      .locator("details")
      .filter({ has: page.getByText("Step timeline", { exact: true }) });
    await timeline.getByText("Step timeline", { exact: true }).click();
    await expect(
      timeline.getByText(
        /^Reassigned from Claude Code \(CLI\) \(haiku\) to Codex \(CLI\).*: Claude Code failed on this task$/,
      ),
    ).toBeVisible();
    await approve.click();
    await expect(page.getByText("Completed", { exact: true })).toBeVisible();
    const branch = (
      await git(
        workspace,
        "branch",
        "--list",
        "--format=%(refname:short)",
        "viscosity/m-*",
      )
    )
      .split("\n")
      .find((name) => /^viscosity\/m-[0-9a-f]{8}$/.test(name));
    expect(await git(workspace, "show", `${branch}:one.txt`)).toBe(
      "revised content t1",
    );
  },
);

heldTest(
  "stops a running task's turn from the board and can retry it in place",
  async ({ page, workspace }) => {
    await openForm(page);
    await start(page, "Stop the held task");
    await page
      .getByRole("button", { name: "Approve Plan", exact: true })
      .click();
    const stop = detail(page).getByRole("button", {
      name: "Stop Turn",
      exact: true,
    });
    await expect(stop).toBeVisible({ timeout: 12000 });
    await stop.click();
    await expect(detail(page).getByRole("alert")).toContainText(
      "The agent turn was cancelled",
      { timeout: 12000 },
    );
    await expect(stop).toHaveCount(0);
    // Nothing reached the base branch.
    expect(await git(workspace, "log", "-1", "--format=%s")).toBe("Fixture");
    await expect(
      detail(page).getByRole("button", { name: "Retry in Place", exact: true }),
    ).toBeVisible();
  },
);
