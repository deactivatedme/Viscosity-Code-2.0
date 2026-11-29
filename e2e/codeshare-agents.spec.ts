import { expect, test } from "@playwright/test";
import type { Page } from "@playwright/test";
import { chmod, writeFile } from "node:fs/promises";
import { createServer } from "node:http";
import { dirname, join, resolve } from "node:path";
import { wsConnection } from "../src/host/wsConnection";
import { joinAsGuest, pair, startSharing } from "./codeshare-fixture";

const captured = resolve(
  "fixtures/agent-streams/claude-multi.ndjson",
).replaceAll("'", "'\"'\"'");

/** A stand-in for the Claude Code CLI that replays a captured stream. */
async function standIn(dir: string) {
  const path = join(dir, "claude-fixture");
  await writeFile(
    path,
    `#!/bin/sh
if [ "$1" = "--version" ]; then printf '2.1.332 (fixture)\\n'; exit 0; fi
if [ "$1" = "auth" ]; then printf '{"loggedIn":true,"authMethod":"fixture","subscriptionType":"test"}\\n'; exit 0; fi
cat >/dev/null
head -n 11 '${captured}' | while IFS= read -r line; do printf '%s\\n' "$line"; sleep 0.02; done
`,
  );
  await chmod(path, 0o755);
  return path;
}

/** OpenAI-compatible provider with a priced model: every reply costs $1.00. */
async function pricedProvider() {
  const server = createServer(async (req, res) => {
    for await (const chunk of req) void chunk;
    if (req.url === "/v1/models") {
      res.writeHead(200, { "content-type": "application/json" });
      res.end(
        JSON.stringify({
          object: "list",
          data: [
            {
              id: "priced-model",
              object: "model",
              pricing: { prompt: "0.0005", completion: "0.0005" },
            },
          ],
        }),
      );
    } else if (req.url === "/v1/chat/completions") {
      res.writeHead(200, { "content-type": "text/event-stream" });
      res.end(
        'data: {"choices":[{"delta":{"content":"Funded reply."},"finish_reason":"stop"}]}\n\n' +
          'data: {"choices":[],"usage":{"prompt_tokens":1000,"completion_tokens":1000}}\n\n' +
          "data: [DONE]\n\n",
      );
    } else {
      res.writeHead(404);
      res.end();
    }
  });
  await new Promise<void>((done) => server.listen(0, "127.0.0.1", done));
  const address = server.address();
  if (!address || typeof address === "string")
    throw new Error("Provider did not bind");
  return {
    url: `http://127.0.0.1:${address.port}/v1`,
    stop: () => {
      server.closeAllConnections();
      server.close();
    },
  };
}

test.use({ actionTimeout: 15_000 });

async function openAgents(page: Page) {
  await page.keyboard.press("Control+Shift+A");
  await expect(page.getByRole("region", { name: "Agents view" })).toBeVisible();
}

async function selectSession(page: Page, title: string) {
  await page
    .getByRole("region", { name: "Agents view" })
    .getByRole("button", { name: new RegExp(title) })
    .first()
    .click();
  await expect(page.getByRole("region", { name: "Agent panel" })).toBeVisible();
}

test("guests propose, the host sends or dismisses, and funded accounts take direct sends", async ({
  browser,
  page,
}) => {
  test.setTimeout(240_000);
  const provider = await pricedProvider();
  const fixture = await pair(browser, page, "agents", async (root) => {
    await writeFile(join(root, "README.md"), "Shared agents fixture\n");
  });
  const { owner, guest } = fixture;
  const host = wsConnection(
    fixture.hostEndpoint.endpoint,
    fixture.hostEndpoint.token,
  );
  try {
    const fake = await standIn(dirname(fixture.root));
    await host.call("settings.set", {
      scope: "user",
      key: "agents.claude.executable",
      value: fake,
    });
    const { id: workspaceId } = await host.call("workspace.open", {
      path: fixture.root,
    });
    const subscription = await host.call("agents.createSession", {
      workspaceId,
      adapterId: "claude-code",
      title: "Pairing with Claude",
    });
    const account = await host.call("accounts.create", {
      provider: "openai-compatible",
      alias: "Team API",
      authMethod: "api_key",
      secret: "sk-e2e-fixture",
      baseUrl: provider.url,
      metered: true,
      allowPlainHttp: true,
    });
    await host.call("accounts.check", { id: account.id });
    const funded = await host.call("agents.createSession", {
      workspaceId,
      adapterId: `api:${account.id}`,
      model: "priced-model",
      title: "Funded API chat",
      confirmMetered: true,
    });

    const invite = await startSharing(owner, fixture.relayUrl);
    await joinAsGuest(owner, guest, invite);

    // The owner shares the Claude session from its header.
    await openAgents(owner);
    await selectSession(owner, "Pairing with Claude");
    await owner.getByRole("button", { name: "Share with guests" }).click();
    await expect(
      owner.getByRole("button", { name: "Shared with guests" }),
    ).toBeVisible();

    // The guest proposes; the button and explanation say who runs the agent.
    await openAgents(guest);
    await selectSession(guest, "Pairing with Claude");
    const propose = guest.getByRole("button", {
      name: "Send to Ada for approval",
    });
    await expect(propose).toBeVisible();
    await expect(
      guest.getByText(
        "Ada's agent runs on their computer. They approve each prompt you send.",
      ),
    ).toBeVisible();
    await guest
      .getByRole("textbox", { name: "Prompt to propose" })
      .fill("Please explain the README");
    await propose.click();
    await expect(
      guest.locator('[data-proposal-status="pending"]'),
    ).toContainText("Please explain the README");
    await guest.screenshot({ path: "tmp/shots/share-proposal-guest.png" });

    const card = owner.getByRole("article", { name: "Grace proposes" });
    await expect(card).toContainText("Please explain the README");
    await expect(
      owner.getByRole("button", { name: /Sharing: manage Codeshare/ }),
    ).toContainText("1");
    await owner.screenshot({ path: "tmp/shots/share-proposal-host.png" });
    await card.getByRole("button", { name: "Send" }).click();
    // The stand-in agent runs; both see the reply and who wrote the prompt.
    for (const view of [owner, guest]) {
      await expect(view.locator("[data-proposed-by]").first()).toHaveText(
        "Grace via Ada",
      );
      await expect(view.locator("[data-agent-event]").last()).toBeVisible();
    }
    await expect(guest.locator('[data-proposal-status="sent"]')).toBeVisible();
    await expect(card).toHaveCount(0);
    await expect
      .poll(
        async () =>
          (await host.call("agents.getSession", { sessionId: subscription.id }))
            .session.status,
      )
      .toBe("idle");
    const before = (
      await host.call("agents.getSession", { sessionId: subscription.id })
    ).events.length;
    expect(before).toBeGreaterThan(2);

    // Dismissed proposals leave no message.
    await guest
      .getByRole("textbox", { name: "Prompt to propose" })
      .fill("Delete everything");
    await propose.click();
    const second = owner.getByRole("article", { name: "Grace proposes" });
    await expect(second).toContainText("Delete everything");
    await second.getByRole("button", { name: "Dismiss" }).click();
    await expect(
      guest.locator('[data-proposal-status="dismissed"]'),
    ).toContainText("Delete everything");
    const after = await host.call("agents.getSession", {
      sessionId: subscription.id,
    });
    expect(after.events.length).toBe(before);
    expect(JSON.stringify(after.events)).not.toContain("Delete everything");

    // A funded API account: direct sends until the budget is used up.
    await host.call("share.markSessionShared", {
      sessionId: funded.id,
      shared: true,
    });
    await host.call("share.update", {
      fundedAccounts: [{ accountId: account.id, budgetUsd: 2.5 }],
    });
    const { participants } = await host.call("share.participants", {});
    const grace = participants.find((item) => item.name === "Grace");
    if (!grace?.permissions) throw new Error("Grace is not a participant");
    await host.call("share.setPermissions", {
      guestId: grace.id,
      permissions: { ...grace.permissions, meteredDirect: true },
    });
    await selectSession(guest, "Funded API chat");
    await expect(guest.locator("[data-budget]")).toHaveText(
      "$2.50 left of $2.50 on Team API",
    );
    for (const [index, left] of ["$1.50", "$0.50"].entries()) {
      await guest
        .getByRole("textbox", { name: "Prompt", exact: true })
        .fill(`funded ${index}`);
      await guest.getByRole("button", { name: "Send", exact: true }).click();
      await expect(guest.locator("[data-budget]")).toHaveText(
        `${left} left of $2.50 on Team API`,
      );
    }
    await guest
      .getByRole("textbox", { name: "Prompt", exact: true })
      .fill("funded 2");
    await guest.getByRole("button", { name: "Send", exact: true }).click();
    await expect(guest.locator("[data-budget]")).toHaveText(
      "Budget used: $3.00 of $2.50 on Team API",
    );
    await expect(
      guest.getByRole("button", { name: "Send", exact: true }),
    ).toBeDisabled();
    const usage = await host.call("share.status", {});
    expect(usage.share?.fundedAccounts[0]?.spentUsd).toBe(3);

    // Granting terminal input asks the owner first.
    await owner.getByRole("button", { name: /^Participants:/ }).click();
    await owner
      .getByRole("dialog", { name: "Participants" })
      .getByRole("switch", { name: "Terminal for Grace" })
      .click();
    const warning = owner.getByRole("dialog", {
      name: "Let Grace type into shared terminals?",
    });
    await expect(warning).toContainText("run commands on this computer");
    // Let the dialog's open transition finish before the screenshot.
    await owner.waitForTimeout(400);
    await owner.screenshot({ path: "tmp/shots/share-terminal-warning.png" });
    await warning.getByRole("button", { name: "Cancel" }).click();
    await expect
      .poll(async () => {
        const list = await host.call("share.participants", {});
        return list.participants.find((item) => item.name === "Grace")
          ?.permissions?.terminal;
      })
      .toBe(false);
    await expect(
      guest.getByText(/not available to Codeshare guests/),
    ).toHaveCount(0);
  } finally {
    host.close();
    provider.stop();
    await fixture.cleanup();
  }
});
