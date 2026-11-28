import { mkdir, writeFile } from "node:fs/promises";
import { join } from "node:path";
import { expect } from "@playwright/test";
import { wsConnection } from "../src/host/wsConnection";
import { workspaceTest } from "./workspace-fixture";

const test = workspaceTest(
  async (root) => {
    await mkdir(join(root, "nested"));
    await writeFile(join(root, "README.md"), "Environment fixture");
  },
  async ({ endpoint, token }) => {
    const host = wsConnection(endpoint, token);
    try {
      await host.call("settings.set", {
        scope: "user",
        key: "environments.profiles",
        value: [
          {
            id: "fixture",
            name: "Task Fixture",
            cwd: "nested",
            env: { VC_PROFILE_FIXTURE: "from-profile" },
            tasks: [
              {
                id: "pass",
                label: "Passing check",
                argv: ["node", "-e", "console.log('health-ok');"],
                kind: "test",
              },
              {
                id: "fail",
                label: "Failing check",
                argv: ["node", "-e", "console.log('task-ok'); process.exit(3)"],
                kind: "lint",
              },
            ],
          },
        ],
      });
      await host.call("settings.set", {
        scope: "user",
        key: "environments.active",
        value: "fixture",
      });
    } finally {
      host.close();
    }
  },
);

test("applies the profile to new terminals and streams tasks to Output", async ({
  page,
  workspace,
}) => {
  expect(workspace).toBeTruthy();
  await expect(
    page.getByRole("button", { name: "env: Task Fixture" }),
  ).toBeVisible();
  await page.keyboard.press("Control+Backquote");
  await expect(page.locator(".xterm-helper-textarea")).toBeFocused();
  await page.keyboard.type('printf "%s %s\\n" "$VC_PROFILE_FIXTURE" "$PWD"');
  await page.keyboard.press("Enter");
  await expect(page.locator(".xterm-rows")).toContainText(
    /from-profile .*nested/,
  );
  await page.keyboard.press("Control+Shift+p");
  const palette = page.locator("dialog[open] input");
  await palette.fill("Run Task");
  await page.getByRole("option", { name: /Run Task…/ }).click();
  await page.getByRole("option", { name: /Failing check/ }).click();
  const log = page.getByLabel("Tasks output", { exact: true });
  await expect(log).toContainText("task-ok");
  await expect(log).toContainText("exited with code 3");
});

test("records health checks and grows real history on a second run", async ({
  page,
  workspace,
}) => {
  expect(workspace).toBeTruthy();
  await page.keyboard.press("Control+Shift+p");
  await page.locator("dialog[open] input").fill("Open Project Health");
  await page.getByRole("option", { name: /Open Project Health/ }).click();
  const health = page.getByRole("region", { name: "Project Health" });
  const pass = health.getByRole("article", { name: "Passing check" });
  const fail = health.getByRole("article", { name: "Failing check" });
  await health.getByRole("button", { name: "Run All" }).click();
  await expect(pass.getByText("Passed", { exact: true })).toBeVisible();
  await expect(fail.getByText("Failed", { exact: true })).toBeVisible();
  await expect(fail.getByText(/Exit 3 · \d+ ms/)).toBeVisible();
  await expect(
    page.getByRole("button", { name: "health: 1 failing" }),
  ).toBeVisible();
  await health.getByRole("button", { name: "Run All" }).click();
  await expect(
    pass.getByLabel("Passing check history").locator("span"),
  ).toHaveCount(2);
  await expect(
    fail.getByLabel("Failing check history").locator("span"),
  ).toHaveCount(2);
  await page.screenshot({ path: "tmp/shots/p6b-health.png" });
});
