import { expect } from "@playwright/test";
import type { Page } from "@playwright/test";
import { createServer } from "node:http";
import { readFile, writeFile } from "node:fs/promises";
import { join } from "node:path";
import { workspaceTest } from "./workspace-fixture";

const credential = "fixture-credential-for-loopback";
const badCredential = "fixture-credential-rejected";
const env = "VC_API_FIXTURE_PRESENT";
const unavailableEnv = "VC_API_FIXTURE_UNSET";

const populate = async (root: string) => {
  await writeFile(join(root, "context.txt"), "Fixture file context.");
};
const test = workspaceTest(populate, undefined, false, {
  flags: ["--insecure-memory-secrets"],
  env: { [env]: credential, [unavailableEnv]: undefined },
});
const native = workspaceTest(populate, undefined, false, {
  env: { [env]: credential, DBUS_SESSION_BUS_ADDRESS: undefined },
});

async function provider() {
  const messages: unknown[] = [];
  const server = createServer(async (req, res) => {
    if (req.headers.authorization !== `Bearer ${credential}`) {
      res.writeHead(401, { "content-type": "application/json" });
      res.end(
        JSON.stringify({
          error: {
            message: `Rejected ${req.headers.authorization ?? "missing credential"}`,
          },
        }),
      );
      return;
    }
    if (req.url === "/v1/models" && req.method === "GET") {
      res.writeHead(200, { "content-type": "application/json" });
      res.end(
        JSON.stringify({
          object: "list",
          data: [{ id: "fixture-model", object: "model" }],
        }),
      );
    } else if (req.url === "/v1/chat/completions" && req.method === "POST") {
      const parts = [];
      for await (const bytes of req) parts.push(Buffer.from(bytes));
      messages.push(JSON.parse(Buffer.concat(parts).toString()));
      res.writeHead(200, { "content-type": "text/event-stream" });
      res.write(
        'data: {"choices":[{"delta":{"content":"Hello "},"finish_reason":null}]}\n\n',
      );
      setTimeout(
        () =>
          res.end(
            'data: {"choices":[{"delta":{"content":"from the fixture."},"finish_reason":"stop"}]}\n\n' +
              'data: {"choices":[],"usage":{"prompt_tokens":12,"completion_tokens":4}}\n\n' +
              "data: [DONE]\n\n",
          ),
        35,
      );
    } else {
      res.writeHead(404);
      res.end("Unexpected request");
    }
  });
  await new Promise<void>((resolve) => server.listen(0, "127.0.0.1", resolve));
  const address = server.address();
  if (!address || typeof address === "string")
    throw Error("Fixture server did not bind");
  return {
    url: `http://127.0.0.1:${address.port}/v1`,
    messages,
    stop: () => {
      server.closeAllConnections();
      server.close();
    },
  };
}
async function openStack(page: Page) {
  await page
    .getByRole("navigation", { name: "Activity" })
    .getByRole("button", { name: "Subscription Stack", exact: true })
    .click();
  await expect(
    page.getByRole("heading", { name: "Subscription Stack", exact: true }),
  ).toBeVisible();
}
function accounts(page: Page) {
  return page.getByRole("region", { name: "API accounts", exact: true });
}
async function fillAccount(page: Page, name: string, url: string) {
  await accounts(page)
    .getByRole("button", { name: "Add Account", exact: true })
    .click();
  const form = page.getByRole("dialog", { name: "Add Account", exact: true });
  await form.getByRole("button", { name: "Provider", exact: true }).click();
  await form
    .getByRole("option", { name: "OpenAI-compatible", exact: true })
    .click();
  await form.getByRole("textbox", { name: "Alias", exact: true }).fill(name);
  await form.getByRole("textbox", { name: "Base URL", exact: true }).fill(url);
  return form;
}
async function environment(
  page: Page,
  name: string,
  url: string,
  alsoMissing = false,
) {
  const form = await fillAccount(page, name, url);
  await form
    .getByRole("button", { name: "Authentication", exact: true })
    .click();
  await form
    .getByRole("option", { name: "Environment variable", exact: true })
    .click();
  const input = form.getByRole("textbox", {
    name: "Environment variable",
    exact: true,
  });
  if (alsoMissing) {
    await input.fill(unavailableEnv);
    await expect(
      form.getByText("Not set in the host environment", { exact: true }),
    ).toBeVisible();
  }
  await input.fill(env);
  await expect(
    form.getByText("Set in the host environment", { exact: true }),
  ).toBeVisible();
  await form.getByRole("button", { name: "Add Account", exact: true }).click();
  await expect(
    accounts(page).getByRole("row", { name: new RegExp(name) }),
  ).toContainText("1 models");
}

test("stores, checks, chats with, and removes a loopback API account", async ({
  page,
  workspace,
}) => {
  expect(await readFile(join(workspace, "context.txt"), "utf8")).toContain(
    "Fixture",
  );
  const fixture = await provider();
  try {
    const frames: string[] = [];
    page.on("websocket", (socket) =>
      socket.on("framereceived", ({ payload }) =>
        frames.push(payload.toString()),
      ),
    );
    await page.reload();
    await expect(page.getByRole("tree")).toBeVisible();
    await openStack(page);
    const form = await fillAccount(page, "Loopback Chat", fixture.url);
    // Capture the blank credential control, keeping the synthetic secret out of the artifact.
    await page.screenshot({ path: "tmp/shots/p3a-add-account.png" });
    await form.getByLabel("API key", { exact: true }).fill(credential);
    await form
      .getByRole("button", { name: "Add Account", exact: true })
      .click();
    const account = accounts(page).getByRole("row", { name: /Loopback Chat/ });
    await expect(account).toContainText("1 models");
    await expect(account).toContainText("OK");
    expect(await page.content()).not.toContain(credential);
    await account.getByRole("button", { name: "Models", exact: true }).click();
    await expect(page.getByLabel("Loopback Chat models")).toContainText(
      "fixture-model",
    );
    await expect(page.getByLabel("Loopback Chat models")).toContainText(
      "Unavailable",
    );
    await expect(
      page
        .getByRole("region", { name: "Installed agent tools" })
        .getByRole("heading", { name: "Claude Code", exact: true }),
    ).toBeVisible({ timeout: 15000 });
    await page.screenshot({ path: "tmp/shots/p3a-stack.png" });

    await page
      .getByRole("navigation", { name: "Activity" })
      .getByRole("button", { name: "Agents", exact: true })
      .click();
    await page
      .getByRole("region", { name: "Agents view" })
      .getByRole("button", { name: "New Chat", exact: true })
      .click();
    await page.getByRole("option", { name: /Loopback Chat/ }).click();
    const consent = page.getByRole("dialog", { name: "Use metered API?" });
    await expect(consent).toContainText(
      "Loopback Chat is a metered API account. Requests are billed to you by OpenAI-compatible.",
    );
    await consent
      .getByRole("button", { name: "Use metered API", exact: true })
      .click();
    const panel = page.getByRole("region", { name: "Agent panel" });
    await expect(panel).toContainText(
      "API chat: this agent cannot read or edit files or run commands. Usage is billed by the provider.",
    );
    const input = panel.getByRole("textbox", { name: "Message the agent" });
    const send = panel.getByRole("button", { name: "Send", exact: true });
    await input.fill("Say hello.");
    await expect(send).toBeEnabled();
    await input.press("Enter");
    await expect(panel).toContainText("Hello from the fixture.");
    await expect(panel).toContainText("in 12 · out 4");
    await expect(panel).toContainText("Cost unavailable");
    await page.screenshot({ path: "tmp/shots/p3a-api-chat.png" });
    await input.fill("And again.");
    await expect(send).toBeEnabled();
    await input.press("Enter");
    await expect.poll(() => fixture.messages.length).toBe(2);
    expect(fixture.messages[1]).toMatchObject({
      messages: [
        { role: "user", content: "Say hello." },
        { role: "assistant", content: "Hello from the fixture." },
        { role: "user", content: "And again." },
      ],
    });

    await page
      .getByRole("navigation", { name: "Activity" })
      .getByRole("button", { name: "Explorer", exact: true })
      .click();
    await page
      .getByRole("treeitem", { name: "context.txt", exact: true })
      .click();
    await panel
      .getByRole("button", { name: "Add Active File", exact: true })
      .click();
    await input.fill("Use the attached file.");
    await expect(send).toBeEnabled();
    await input.press("Enter");
    await expect.poll(() => fixture.messages.length).toBe(3);
    expect(fixture.messages[2]).toMatchObject({
      messages: expect.arrayContaining([
        {
          role: "user",
          content: expect.stringContaining(
            "File: context.txt\n```\nFixture file context.",
          ),
        },
      ]),
    });
    await openStack(page);
    await environment(page, "Environment Chat", fixture.url, true);
    const invalid = await fillAccount(page, "Invalid Chat", fixture.url);
    await invalid.getByLabel("API key", { exact: true }).fill(badCredential);
    await invalid
      .getByRole("button", { name: "Add Account", exact: true })
      .click();
    const invalidRow = accounts(page).getByRole("row", {
      name: /Invalid Chat/,
    });
    await expect(invalidRow).toContainText("Authentication failed");
    await expect(invalidRow).toContainText("Rejected Bearer [redacted]");
    await account.getByRole("button", { name: "Delete", exact: true }).click();
    await page
      .getByRole("dialog", { name: /Delete Loopback Chat/ })
      .getByRole("button", { name: "Delete Account", exact: true })
      .click();
    await expect(account).toHaveCount(0);
    await expect(
      panel.getByText("API account unavailable.", { exact: false }).last(),
    ).toBeVisible();
    expect(await page.content()).not.toContain(badCredential);
    expect(frames.length).toBeGreaterThan(0);
    expect(frames.join("\n")).not.toContain(credential);
    expect(frames.join("\n")).not.toContain(badCredential);
  } finally {
    fixture.stop();
  }
});

native(
  "refuses a stored key without Secret Service and supports environment accounts",
  async ({ page, workspace }) => {
    expect(workspace).toBeTruthy();
    const fixture = await provider();
    try {
      await openStack(page);
      await expect(
        page
          .getByRole("status")
          .filter({ hasText: "Linux Secret Service is unavailable" }),
      ).toContainText("environment-variable account");
      const form = await fillAccount(page, "Refused Chat", fixture.url);
      await form.getByLabel("API key", { exact: true }).fill(credential);
      await expect(form.getByRole("alert")).toContainText(
        "no D-Bus session bus",
      );
      await expect(
        form.getByRole("button", { name: "Add Account", exact: true }),
      ).toBeDisabled();
      await form.getByRole("button", { name: "Cancel", exact: true }).click();
      await environment(page, "Native Environment Chat", fixture.url);
    } finally {
      fixture.stop();
    }
  },
);
