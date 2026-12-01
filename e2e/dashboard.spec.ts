import { expect } from "@playwright/test";
import type { Page } from "@playwright/test";
import { execFile } from "node:child_process";
import { chmod, mkdir, readFile, writeFile } from "node:fs/promises";
import { join, resolve } from "node:path";
import { promisify } from "node:util";
import { wsConnection } from "../src/host/wsConnection";
import { workspaceTest } from "./workspace-fixture";

// Scenario B: three independent tasks, three stand-in agents, one worktree each; the
// dashboard shows their progress and the test result of the task that validates.
const runFile = promisify(execFile);
async function git(root: string, ...args: string[]) {
  return (await runFile("git", ["-C", root, ...args])).stdout.trim();
}
const markers = (root: string) => join(root, ".git", "mission-markers");
const tasks = [
  ["t1", "Create first result", "one.txt"],
  ["t2", "Create second result", "two.txt"],
  ["t3", "Create third result", "three.txt"],
] as const;

async function populate(root: string) {
  await git(root, "init", "-b", "main");
  await git(root, "config", "--local", "user.name", "Dashboard Fixture");
  await git(root, "config", "--local", "user.email", "fixture@example.test");
  await git(root, "config", "--local", "commit.gpgsign", "false");
  await writeFile(join(root, "README.md"), "Base repository\n");
  // Every stand-in writes its file, then waits for the release marker.
  await writeFile(
    join(root, "mission-fixture.json"),
    JSON.stringify({
      hold: true,
      writeBeforeHold: true,
      markerDir: markers(root),
      tasks: tasks.map(([key, title, file]) => ({
        key,
        title,
        description: `Write ${file}`,
        files: [file],
        dependsOn: [],
      })),
    }),
  );
  await git(root, "add", "-A", "--");
  await git(root, "commit", "-m", "Fixture");
  await mkdir(markers(root), { recursive: true });
}

type Connection = { endpoint: string; token: string; root: string };
async function createMission({ endpoint, token, root }: Connection) {
  const agent = join(root, ".git", "claude-fixture");
  await writeFile(
    agent,
    await readFile(resolve("crates/vc-host/tests/fixtures/mission-agent.py")),
  );
  await chmod(agent, 0o755);
  const host = wsConnection(endpoint, token);
  try {
    await host.call("settings.set", {
      scope: "user",
      key: "agents.claude.executable",
      value: agent,
    });
    const { id } = await host.call("workspace.open", { path: root });
    const role = (permissionMode: string) => ({
      adapterId: "claude-code",
      model: "haiku",
      permissionMode,
      instructions: null,
    });
    // Tasks written by the user: no planner turn; t1 runs its own validation command.
    await host.call("missions.create", {
      workspaceId: id,
      title: "Parallel fixture work",
      goal: "Write the three result files.",
      crew: {
        planner: role("plan"),
        implementers: [role("acceptEdits")],
        reviewer: null,
      },
      options: {
        maxParallel: 3,
        approvePlan: false,
        approveMerges: false,
        maxReviewRounds: 1,
        validation: null,
      },
      tasks: tasks.map(([key, title, file]) => ({
        key,
        title,
        description: `Write ${file}`,
        dependsOn: [],
        files: [file],
        ...(key === "t1"
          ? {
              spec: {
                assignee: null,
                scope: [],
                interfaces: [],
                acceptance: [],
                docs: [],
                priority: 0,
                completion: {
                  kind: "validation",
                  argv: ["node", "--version"],
                  timeoutSecs: 30,
                },
              },
            }
          : {}),
      })),
    });
  } finally {
    host.close();
  }
}

const test = workspaceTest(populate, createMission);

// The same mission, and two conversations with an ACP stand-in that wait for a permission.
const acpAgent = resolve("crates/viscosityd/tests/fixtures/acp_agent.py");
const withPermissions = workspaceTest(populate, async (connection) => {
  await createMission(connection);
  const host = wsConnection(connection.endpoint, connection.token);
  try {
    // Three mission tasks hold slots; the host-wide ceiling also counts these two turns.
    await host.call("settings.set", {
      scope: "user",
      key: "orchestrator.maxConcurrentProcesses",
      value: 8,
    });
    await host.call("settings.set", {
      scope: "user",
      key: "agents.acp.custom",
      value: [
        {
          id: "fixture-acp",
          name: "Fixture ACP",
          command: "python3",
          args: [acpAgent],
        },
      ],
    });
    const { id } = await host.call("workspace.open", { path: connection.root });
    for (const text of ["Update the fixture", "Please reject this edit"]) {
      const session = await host.call("agents.createSession", {
        workspaceId: id,
        adapterId: "fixture-acp",
      });
      await host.call("agents.send", { sessionId: session.id, text });
    }
  } finally {
    host.close();
  }
});

const dashboard = (page: Page) =>
  page.getByRole("region", { name: "Agents Dashboard" });
const agent = (page: Page, title: string) =>
  dashboard(page).getByRole("treeitem", { name: new RegExp(`: ${title}$`) });
const column = (page: Page, title: string, name: string) =>
  agent(page, title).locator(`[data-column="${name}"]`);

test("three agents in their own worktrees: milestones, a test result, a diff and cancel", async ({
  page,
  workspace,
}) => {
  await page
    .getByRole("navigation", { name: "Activity" })
    .getByRole("button", { name: "Agents Dashboard", exact: true })
    .click();
  await expect(dashboard(page)).toBeVisible();
  await expect(
    dashboard(page).getByRole("heading", {
      name: "Mission · Parallel fixture work · running",
    }),
  ).toBeVisible({ timeout: 20000 });
  // Each stand-in has written its file in its own worktree and is waiting.
  for (const [, title] of tasks) {
    await expect(column(page, title, "State")).toHaveText("Running", {
      timeout: 20000,
    });
    await expect(column(page, title, "Files changed")).toHaveText("1 file");
    await expect(column(page, title, "Agent")).toHaveText(
      "Claude Code (CLI) · haiku",
    );
  }
  const places = await Promise.all(
    tasks.map(([, title]) => column(page, title, "Environment").textContent()),
  );
  expect(new Set(places).size).toBe(3);
  await expect(column(page, "Create first result", "Progress")).toHaveText(
    "1 of 5 steps: started",
  );
  await expect(column(page, "Create second result", "Progress")).toHaveText(
    "1 of 4 steps: started",
  );
  await expect(column(page, "Create first result", "Usage")).toHaveText(
    "Unavailable",
  );
  await page.screenshot({ path: "tmp/shots/dashboard-running.png" });

  // One click from a changed file opens its diff.
  await agent(page, "Create first result").click();
  const details = page.getByRole("complementary", { name: "Agent details" });
  await expect(
    details.getByRole("heading", { name: "Create first result" }),
  ).toBeVisible();
  await details.getByRole("button", { name: "new one.txt" }).click();
  await expect(
    page.getByRole("tab", { name: "one.txt (Working Tree)" }),
  ).toBeVisible();
  await expect(
    page.locator(".monaco-diff-editor .editor.modified .view-lines"),
  ).toContainText("first content t1");
  await page.getByRole("tab", { name: "Agents Dashboard" }).click();

  // Cancel the third agent's turn from the dashboard: its task stops as cancelled.
  await agent(page, "Create third result").click();
  await details
    .getByRole("button", { name: "Cancel Turn", exact: true })
    .click();
  await expect(column(page, "Create third result", "State")).toHaveText(
    "Cancelled",
    { timeout: 15000 },
  );

  // Released, the other two commit, t1 validates, both merge: the milestones advance.
  await writeFile(join(markers(workspace), "release"), "");
  await expect(column(page, "Create first result", "Progress")).toHaveText(
    "5 of 5 steps: started, first output, committed, validated (exit 0), merged",
    { timeout: 20000 },
  );
  await expect(column(page, "Create second result", "Progress")).toHaveText(
    "4 of 4 steps: started, first output, committed, merged",
    { timeout: 20000 },
  );
  await expect(column(page, "Create third result", "Progress")).toHaveText(
    "1 of 4 steps: started",
  );

  // The validation run is listed with the agent that produced it.
  await dashboard(page).getByRole("tab", { name: "Test Results" }).click();
  const result = dashboard(page)
    .getByRole("tree", { name: "Test results" })
    .getByRole("treeitem");
  await expect(result).toHaveCount(1);
  await expect(result).toContainText("node --version");
  await expect(result).toContainText("exit 0");
  await agent(page, "Create second result").click();
  await result.click();
  await expect(agent(page, "Create first result")).toHaveAttribute(
    "aria-selected",
    "true",
  );
  await page.screenshot({ path: "tmp/shots/dashboard-done.png" });
});

const fact = (details: ReturnType<Page["getByRole"]>, name: string) =>
  details.locator(`dt:text-is("${name}") + dd`);

withPermissions(
  "row actions: allow, deny, pause, resume, open terminal, hand off, cancel mission",
  async ({ page, workspace }) => {
    await page
      .getByRole("navigation", { name: "Activity" })
      .getByRole("button", { name: "Agents Dashboard", exact: true })
      .click();
    const details = page.getByRole("complementary", { name: "Agent details" });
    const permission = details.getByRole("region", {
      name: "Permission request",
    });

    // Allow answers the first request with the vendor's allow option, Deny the second
    // with its reject option (the stand-in fails its turn on any other answer).
    for (const [title, answer] of [
      ["Update the fixture", "Allow"],
      ["Please reject this edit", "Deny"],
    ] as const) {
      await expect(column(page, title, "State")).toHaveText(
        "Waiting for approval",
        { timeout: 20000 },
      );
      await agent(page, title).click();
      await expect(permission).toContainText("Update sample.txt");
      await expect(fact(details, "Directory")).toHaveText(workspace);
      await permission
        .getByRole("button", { name: answer, exact: true })
        .click();
      await expect(permission).toBeHidden();
      await expect(column(page, title, "State")).toHaveText("Completed", {
        timeout: 15000,
      });
      await expect(column(page, title, "Last error")).toHaveText("None");
    }

    // Hand off a finished conversation: the existing hand-off dialog opens for it.
    await details.getByRole("button", { name: "Hand Off…" }).click();
    const handoff = page.getByRole("dialog", {
      name: "Hand Off to Another Agent",
    });
    await expect(handoff).toBeVisible();
    await handoff.getByRole("button", { name: "Cancel", exact: true }).click();
    await expect(handoff).toBeHidden();
    await page.getByRole("tab", { name: "Agents Dashboard" }).click();

    // A terminal opens in the task's own worktree.
    await expect(column(page, "Create first result", "State")).toHaveText(
      "Running",
      { timeout: 20000 },
    );
    await agent(page, "Create first result").click();
    const worktree = await fact(details, "Directory").textContent();
    expect(worktree).toBeTruthy();
    await details.getByRole("button", { name: "Open Terminal" }).click();
    const terminal = page
      .getByRole("region", { name: "Terminal panel" })
      .getByRole("region", { name: "Terminal pane 1", exact: true });
    await expect(terminal).toBeVisible();
    await terminal.click();
    await page.keyboard.type("pwd", { delay: 0 });
    await page.keyboard.press("Enter");
    await expect
      .poll(async () =>
        // A long path wraps onto the next row.
        (await terminal.locator(".xterm-rows > div").allTextContents())
          .join("")
          .replaceAll(" ", " "),
      )
      .toContain(worktree ?? "");
    await page.getByRole("tab", { name: "Agents Dashboard" }).click();

    // Pause and resume the mission, then cancel it after the confirmation.
    const heading = (status: string) =>
      dashboard(page).getByRole("heading", {
        name: `Mission · Parallel fixture work · ${status}`,
      });
    await agent(page, "Create second result").click();
    await details.getByRole("button", { name: "Pause Mission" }).click();
    await expect(heading("paused")).toBeVisible();
    await details.getByRole("button", { name: "Resume Mission" }).click();
    await expect(heading("running")).toBeVisible();
    await details.getByRole("button", { name: "Cancel Mission…" }).click();
    const confirm = page.getByRole("dialog", { name: "Cancel this mission?" });
    await confirm.getByRole("button", { name: "Cancel Mission" }).click();
    await expect(heading("cancelled")).toBeVisible({ timeout: 15000 });
    for (const [, title] of tasks)
      await expect(column(page, title, "State")).toHaveText("Cancelled", {
        timeout: 15000,
      });
    await page.screenshot({ path: "tmp/shots/dashboard-actions.png" });
  },
);
