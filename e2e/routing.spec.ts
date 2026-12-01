import { expect } from "@playwright/test";
import type { Page } from "@playwright/test";
import { createServer } from "node:http";
import { chmod, readFile, realpath, writeFile } from "node:fs/promises";
import { join } from "node:path";
import { workspaceTest } from "./workspace-fixture";
import { wsConnection } from "../src/host/wsConnection";

const key = "loopback-routing-fixture";
// The scripted limit stream's reset, an hour from the start of this run, and the reason
// the host gives for it (chrono's RFC 3339 form).
const resetsAt = Math.floor(Date.now() / 1000) + 3600;
const limitedUntil = new Date(resetsAt * 1000)
  .toISOString()
  .replace(".000Z", "+00:00");
const test = workspaceTest(
  async (root) => {
    await writeFile(join(root, "README.md"), "Routing fixture workspace.");
    const mock = join(root, "claude-fixture");
    // A prompt that asks for the limit gets the scripted limit stream (see
    // crates/vc-agents/tests/fixtures/README.md): a refused limit report, then a failed turn.
    // Its reset time is moved to `resetsAt` so the reason checked below stays true.
    const limited = join(root, "claude-limit.ndjson");
    await writeFile(
      limited,
      (
        await readFile(
          join(
            process.cwd(),
            "crates/vc-agents/tests/fixtures/claude-limit-rejected.ndjson",
          ),
          "utf8",
        )
      ).replaceAll('"resetsAt":1800000000', `"resetsAt":${resetsAt}`),
    );
    await writeFile(
      mock,
      `#!/bin/sh
if [ "$1" = "--version" ]; then printf '2.1.0 (fixture)\\n'; exit 0; fi
if [ "$1" = "auth" ]; then printf '{"loggedIn":true,"authMethod":"fixture"}\\n'; exit 0; fi
prompt=$(cat)
printf '%s\\n\\n' "$prompt" >> prompts.log
case "$prompt" in *"hit the limit"*) cat '${limited}'; exit 0;; esac
printf '%s\\n' '{"type":"system","subtype":"init","session_id":"fixture"}' '{"type":"assistant","message":{"id":"fixture","content":[{"type":"text","text":"Fixture Claude reply."}]}}' '{"type":"result","subtype":"success","is_error":false,"total_cost_usd":0.004,"usage":{"input_tokens":7,"output_tokens":5,"cache_read_input_tokens":2}}'
`,
    );
    await chmod(mock, 0o755);
    // Codex replays its captured stream; it is signed in once the test creates the marker.
    const codex = join(root, "codex-fixture");
    const stream = join(
      process.cwd(),
      "fixtures/agent-streams/codex-stream.ndjson",
    );
    await writeFile(
      codex,
      `#!/bin/sh
if [ "$1" = "--version" ]; then printf 'codex-cli 0.172.0 (fixture)\\n'; exit 0; fi
if [ "$1" = "login" ]; then
  if [ -f '${join(root, "codex-signed-in")}' ]; then printf 'Logged in using ChatGPT\\n'; exit 0; fi
  printf 'Not logged in\\n'; exit 1
fi
cat > /dev/null
pwd >> '${join(root, "codex-cwd.log")}'
cat '${stream}'
`,
    );
    await chmod(codex, 0o755);
  },
  async ({ root, token, endpoint }) => {
    const host = wsConnection(endpoint, token);
    try {
      await host.call("settings.set", {
        scope: "user",
        key: "agents.claude.executable",
        value: join(root, "claude-fixture"),
      });
      await host.call("settings.set", {
        scope: "user",
        key: "agents.codex.executable",
        value: join(root, "codex-fixture"),
      });
    } finally {
      host.close();
    }
  },
  false,
  { flags: ["--insecure-memory-secrets"], env: { PATH: "/usr/bin:/bin" } },
);

async function provider() {
  let fail = true;
  const server = createServer(async (req, res) => {
    if (req.headers.authorization !== `Bearer ${key}`) {
      res.writeHead(401);
      res.end();
      return;
    }
    if (req.url === "/v1/models") {
      res.writeHead(200, { "content-type": "application/json" });
      res.end(
        JSON.stringify({
          data: [
            {
              id: "fixture-model",
              pricing: { prompt: "0.000002", completion: "0.000003" },
            },
          ],
        }),
      );
      return;
    }
    if (req.url !== "/v1/chat/completions") {
      res.writeHead(404);
      res.end();
      return;
    }
    const body: Buffer[] = [];
    for await (const chunk of req) body.push(Buffer.from(chunk));
    const submitted = JSON.parse(Buffer.concat(body).toString()) as {
      model?: string;
    };
    if (submitted.model !== "fixture-model") {
      res.writeHead(400);
      res.end("Wrong fixture model");
      return;
    }
    if (fail) {
      res.writeHead(429, {
        "content-type": "application/json",
        "retry-after": "9",
      });
      res.end('{"error":{"message":"Fixture rate limit"}}');
    } else {
      res.writeHead(200, { "content-type": "text/event-stream" });
      res.end(
        'data: {"choices":[{"delta":{"content":"Priced API reply."},"finish_reason":"stop"}]}\n\n' +
          'data: {"choices":[],"usage":{"prompt_tokens":12,"completion_tokens":4}}\n\n' +
          "data: [DONE]\n\n",
      );
    }
  });
  await new Promise<void>((resolve) => server.listen(0, "127.0.0.1", resolve));
  const a = server.address();
  if (!a || typeof a === "string") throw Error("Fixture server did not bind");
  return {
    url: `http://127.0.0.1:${a.port}/v1`,
    succeed: () => {
      fail = false;
    },
    stop: () => {
      server.closeAllConnections();
      server.close();
    },
  };
}

const rail = (page: Page, name: string) =>
  page
    .getByRole("navigation", { name: "Activity" })
    .getByRole("button", { name, exact: true });
const agent = (page: Page) => page.getByRole("region", { name: "Agent panel" });
const composer = (page: Page) =>
  agent(page).getByRole("textbox", { name: "Message the agent" });
async function send(page: Page, text: string) {
  const input = composer(page);
  await input.fill(text);
  await input.press("Enter");
}
async function openAgent(page: Page) {
  const button = rail(page, "Agents");
  if ((await button.getAttribute("aria-pressed")) !== "true")
    await button.click();
}
async function newChat(page: Page, account?: string) {
  await openAgent(page);
  await page
    .getByRole("region", { name: "Agents view" })
    .getByRole("button", { name: "New Chat", exact: true })
    .click();
  if (account)
    await page.getByRole("option", { name: new RegExp(account) }).click();
}
async function stack(page: Page) {
  await rail(page, "Subscription Stack").click();
}
const usage = (page: Page) =>
  page.getByRole("region", { name: "Usage", exact: true });
const routing = (page: Page) =>
  page.getByRole("region", { name: "Routing", exact: true });
async function mode(page: Page, label: string) {
  await routing(page)
    .getByRole("button", { name: "Routing mode", exact: true })
    .click();
  await page.getByRole("option", { name: label, exact: true }).click();
}
async function save(page: Page) {
  await routing(page)
    .getByRole("button", { name: "Save Routing Policy" })
    .click();
  await expect(
    routing(page).getByText("Routing policy saved.", { exact: true }),
  ).toBeVisible();
}
async function add(page: Page, url: string) {
  await page
    .getByRole("region", { name: "API accounts" })
    .getByRole("button", { name: "Add Account" })
    .click();
  const form = page.getByRole("dialog", { name: "Add Account" });
  await form.getByRole("button", { name: "Provider", exact: true }).click();
  await form
    .getByRole("option", { name: "OpenAI-compatible", exact: true })
    .click();
  await form.getByRole("textbox", { name: "Alias" }).fill("Priced Fixture API");
  await form.getByRole("textbox", { name: "Base URL" }).fill(url);
  await form.getByLabel("API key", { exact: true }).fill(key);
  await form.getByRole("button", { name: "Add Account", exact: true }).click();
  await expect(
    page
      .getByRole("region", { name: "API accounts" })
      .getByRole("row", { name: /Priced Fixture API/ }),
  ).toContainText("1 models");
}

test("records usage, recommends agents, offers handoff, and enforces explicit spending limits", async ({
  page,
  workspace,
}) => {
  test.setTimeout(65_000);
  const fixture = await provider();
  try {
    await newChat(page);
    await send(page, "Record the fixture usage.");
    await expect(agent(page)).toContainText("Fixture Claude reply.");
    await stack(page);
    await page.keyboard.press("Control+Alt+B");
    await expect(agent(page)).toHaveCount(0);

    const row = usage(page).getByRole("row", { name: /Claude Code/ });
    await expect(row).toContainText("reported");
    await expect(row).toContainText("$0.004");
    await expect(row).toContainText("7");
    const bar = usage(page).getByRole("img", {
      name: /Claude Code \(CLI\) 14 tokens, 1 turns/,
    });
    await expect(bar).toBeVisible();
    await bar.focus();
    await expect(usage(page).getByRole("tooltip")).toContainText("14 tokens");
    await usage(page)
      .getByRole("heading", { name: "Usage", exact: true })
      .scrollIntoViewIfNeeded();
    await page.screenshot({ path: "tmp/shots/p3b-usage.png" });

    await add(page, fixture.url);
    await mode(page, "Cost");
    await save(page);
    await routing(page)
      .getByRole("heading", { name: "Routing", exact: true })
      .scrollIntoViewIfNeeded();
    await page.screenshot({ path: "tmp/shots/p3b-routing.png" });
    await newChat(page, "Priced Fixture API");
    await page
      .getByRole("dialog", { name: "Use metered API?" })
      .getByRole("button", { name: "Use metered API" })
      .click();
    await expect(
      agent(page).getByRole("button", {
        name: "Recommended: Claude Code (CLI)",
      }),
    ).toBeVisible();
    await agent(page).getByText("Why?", { exact: true }).click();
    await expect(
      agent(page).getByText("not metered", { exact: true }),
    ).toBeVisible();
    await page.screenshot({ path: "tmp/shots/p3b-recommend.png" });
    await agent(page).getByText("Why?", { exact: true }).click();

    await send(page, "Preserve this handoff objective.");
    await expect(agent(page)).toContainText(
      "Fixture rate limit (retryAfter: 9s)",
    );
    await agent(page).getByRole("button", { name: "Hand Off To…" }).click();
    const dialog = page.getByRole("dialog", { name: "Hand Off To…" });
    await expect(dialog).toContainText("not metered");
    await expect(dialog).toContainText(
      "Priced Fixture API · cannot access files",
    );
    await expect(
      dialog.getByRole("textbox", { name: "Objective" }),
    ).toHaveValue("Preserve this handoff objective.");
    await expect(
      dialog.getByRole("radio", { name: /Claude Code/ }),
    ).toBeChecked();
    await dialog.getByRole("button", { name: "Hand Off", exact: true }).click();
    const handoff = agent(page).getByRole("region", {
      name: "Handoff",
      exact: true,
    });
    await expect(handoff).toContainText("Priced Fixture API → Claude Code");
    await expect(composer(page)).toHaveValue(
      "Continue from the handoff above.",
    );
    await handoff.getByText("Handoff package", { exact: true }).click();
    await expect(handoff).toContainText("Preserve this handoff objective.");
    await page.screenshot({ path: "tmp/shots/p3b-handoff.png" });
    await composer(page).press("Enter");
    await expect(agent(page)).toContainText("Fixture Claude reply.");
    expect(await readFile(join(workspace, "prompts.log"), "utf8")).toContain(
      "## Objective\nPreserve this handoff objective.",
    );

    await stack(page);
    await routing(page)
      .getByRole("button", { name: "Workspace", exact: true })
      .click();
    const modeButton = routing(page).getByRole("button", {
      name: "Routing mode",
      exact: true,
    });
    await expect(modeButton).toHaveText("Cost");
    await mode(page, "Ordered");
    await routing(page)
      .getByRole("spinbutton", { name: "Daily limit (USD)" })
      .fill("0.000001");
    await save(page);
    await routing(page)
      .getByRole("button", { name: "User", exact: true })
      .click();
    await expect(modeButton).toHaveText("Cost");
    await expect(
      routing(page).getByRole("spinbutton", { name: "Daily limit (USD)" }),
    ).toHaveValue("");

    fixture.succeed();
    await newChat(page, "Priced Fixture API");
    await expect(agent(page)).toContainText("API chat:");
    await send(page, "First priced turn.");
    await expect(agent(page)).toContainText("Priced API reply.");
    await send(page, "Second priced turn.");
    const spending = page.getByRole("dialog", {
      name: "Spending limit reached",
    });
    await expect(spending).toContainText("$0.000001");
    await expect(spending).toContainText("$0.000036");
    await spending.getByRole("button", { name: "Send Anyway" }).click();
    await expect(
      agent(page).getByText("Priced API reply.", { exact: true }),
    ).toHaveCount(2);
  } finally {
    fixture.stop();
  }
});

test("offers a handoff when a subscription agent hits its limit, with each agent's reason", async ({
  page,
  workspace,
}) => {
  test.setTimeout(65_000);
  await newChat(page);
  await send(page, "Work until you hit the limit.");
  await expect(agent(page)).toContainText("Scripted stand-in failure text");
  await agent(page).getByRole("button", { name: "Hand Off To…" }).click();
  let dialog = page.getByRole("dialog", { name: "Hand Off To…" });
  // Nothing else is signed in: each agent says why it is not offered.
  await expect(dialog).toContainText("No eligible agents.");
  // Its own limit report keeps Claude Code out until the reported reset.
  await expect(dialog).toContainText(
    `Claude Code (CLI) · rate limited until ${limitedUntil}`,
  );
  await expect(dialog).toContainText("Codex (CLI) · not signed in");
  await expect(dialog.getByRole("textbox", { name: "Objective" })).toHaveValue(
    "Work until you hit the limit.",
  );
  await dialog.getByText("Observed by the host", { exact: true }).click();
  await expect(dialog).toContainText("Known failures");
  await expect(
    dialog.getByRole("button", { name: "Hand Off", exact: true }),
  ).toBeDisabled();
  await page.screenshot({ path: "tmp/shots/handoff-limit-offer.png" });
  await dialog.getByRole("button", { name: "Cancel" }).click();

  // Once Codex is signed in it is offered and preselected; nothing switches by itself.
  await writeFile(join(workspace, "codex-signed-in"), "");
  await agent(page).getByRole("button", { name: "Hand Off To…" }).click();
  dialog = page.getByRole("dialog", { name: "Hand Off To…" });
  await expect(dialog.getByRole("radio", { name: /Codex/ })).toBeChecked();
  await dialog
    .getByRole("textbox", { name: "Next actions" })
    .fill("Finish the task");
  await page.screenshot({ path: "tmp/shots/handoff-limit-dialog.png" });
  await dialog.getByRole("button", { name: "Hand Off", exact: true }).click();
  const handoff = agent(page).getByRole("region", {
    name: "Handoff",
    exact: true,
  });
  await expect(handoff).toContainText("Claude Code (CLI) → Codex (CLI)");
  await handoff.getByText("Handoff package", { exact: true }).click();
  await expect(handoff).toContainText("- Finish the task");
  await expect(handoff).toContainText("## Working directory");

  // The receiving Codex session runs its turn in the source session's directory. The
  // adapter list is probed again so the client sees Codex signed in.
  await page.keyboard.press("Control+Shift+P");
  const palette = page.getByRole("combobox", { name: "Type a command" });
  await palette.fill("Refresh Adapters");
  await palette.press("Enter");
  await expect(composer(page)).toHaveValue("Continue from the handoff above.");
  await composer(page).press("Enter");
  // The captured Codex stream answers "ok".
  await expect(agent(page).getByText("ok", { exact: true })).toBeVisible({
    timeout: 20_000,
  });
  expect(
    (await readFile(join(workspace, "codex-cwd.log"), "utf8")).trim(),
  ).toBe(await realpath(workspace));
});
