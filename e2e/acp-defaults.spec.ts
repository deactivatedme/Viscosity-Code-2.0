import { expect } from "@playwright/test";
import { chmod, mkdir, writeFile } from "node:fs/promises";
import { delimiter, join } from "node:path";
import { wsConnection } from "../src/host/wsConnection";
import { workspaceTest } from "./workspace-fixture";

function fixture(showCli: boolean, installed: boolean) {
  return workspaceTest(
    async (root) => {
      await mkdir(join(root, "fixture-bin"));
      const npm = join(root, "fixture-bin", "npm");
      await writeFile(npm, "#!/bin/sh\nprintf 'npm %s\\n' \"$*\"\n");
      await chmod(npm, 0o755);
      const legacy = join(root, "claude-standin");
      await writeFile(
        legacy,
        `#!/bin/sh
case "$1" in
  --version) printf 'fixture 1.0\\n' ;;
  auth) printf '%s\\n' '{"loggedIn":true,"subscriptionType":"fixture"}' ;;
  *) exit 1 ;;
esac
`,
      );
      await chmod(legacy, 0o755);
      if (installed) {
        const standin = join(root, "acp-standin");
        await writeFile(
          standin,
          `#!/bin/sh
if [ "$1" = "--version" ]; then echo "0.0.1"; exit 0; fi
exec python3 -c 'import sys,json
for line in sys.stdin:
 r=json.loads(line)
 if "id" not in r: continue
 result={"protocolVersion":1,"agentCapabilities":{},"authMethods":[]} if r["method"]=="initialize" else {"sessionId":"fixture"} if r["method"]=="session/new" else {"stopReason":"end_turn"}
 print(json.dumps({"jsonrpc":"2.0","id":r["id"],"result":result}),flush=True)'
`,
        );
        await chmod(standin, 0o755);
      }
    },
    async ({ endpoint, token, root }) => {
      const host = wsConnection(endpoint, token);
      try {
        await host.call("settings.set", {
          scope: "user",
          key: "agents.showCliIntegrations",
          value: showCli,
        });
        // A profile from before ACP-first: the stored default is the CLI integration.
        await host.call("settings.set", {
          scope: "user",
          key: "agents.defaultAdapter",
          value: "claude-code",
        });
        await host.call("settings.set", {
          scope: "user",
          key: "agents.claude.executable",
          value: join(root, "claude-standin"),
        });
        await host.call("settings.set", {
          scope: "user",
          key: "agents.acp.overrides",
          value: {
            "claude-acp": join(root, installed ? "acp-standin" : "absent-acp"),
            "codex-acp": join(root, "absent-codex-acp"),
            "devin-acp": join(root, "absent-devin"),
          },
        });
      } finally {
        host.close();
      }
    },
    false,
    { env: { PATH: `fixture-bin${delimiter}${process.env.PATH ?? ""}` } },
  );
}
const acpFirst = fixture(false, true);
const cliShown = fixture(true, true);
const missing = fixture(false, false);
acpFirst(
  "a stored CLI default resolves to Claude Code over ACP and the CLI is hidden",
  async ({ page, workspace }) => {
    expect(workspace).toBeTruthy();
    await page.keyboard.press("Control+Shift+A");
    const sidebar = page.getByRole("region", { name: "Agents view" });
    await expect(
      sidebar.getByRole("region", { name: "Claude Code", exact: true }),
    ).toContainText("0.0.1");
    await expect(
      sidebar.getByRole("region", { name: "Claude Code (CLI)", exact: true }),
    ).toHaveCount(0);
    await page.getByRole("button", { name: "New Chat", exact: true }).click();
    const adapter = page
      .getByRole("region", { name: "Agent panel" })
      .getByLabel("Adapter", { exact: true });
    await expect(adapter).toHaveText("Claude Code");
    await adapter.click();
    await expect(
      page.getByRole("option", { name: "Claude Code (CLI)" }),
    ).toHaveCount(0);
    await page.keyboard.press("Escape");
  },
);
cliShown(
  "with CLI integrations shown, the stored CLI default is kept and labelled",
  async ({ page, workspace }) => {
    expect(workspace).toBeTruthy();
    await page.keyboard.press("Control+Shift+A");
    await expect(
      page.getByRole("region", { name: "Claude Code", exact: true }),
    ).toContainText("0.0.1");
    await page.getByRole("button", { name: "New Chat", exact: true }).click();
    await expect(
      page
        .getByRole("region", { name: "Agent panel" })
        .getByLabel("Adapter", { exact: true }),
    ).toHaveText("Claude Code (CLI)");
  },
);
missing(
  "missing ACP adapter exposes install and runs npm in a visible terminal",
  async ({ page, workspace }) => {
    expect(workspace).toBeTruthy();
    await page.keyboard.press("Control+Shift+A");
    const row = page.getByRole("region", {
      name: "Claude Code",
      exact: true,
    });
    await expect(row).toContainText("Adapter not installed");
    await expect(row).toContainText(
      "npm install -g @agentclientprotocol/claude-agent-acp",
    );
    await row.getByRole("button", { name: "Install in Terminal" }).click();
    await expect(
      page
        .getByRole("region", { name: "Terminal panel" })
        .locator(".xterm-rows"),
    ).toContainText("npm install -g @agentclientprotocol/claude-agent-acp");
  },
);
