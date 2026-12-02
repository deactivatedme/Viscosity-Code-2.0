// Devin cloud sessions driven through the UI against a local conformance server. The server
// implements Devin's REST API v3 as the research read it in the vendor's beta SDK
// (docs/INTEGRATIONS.md). It is a stand-in: the live Devin API is never contacted.
import { expect } from "@playwright/test";
import type { Page } from "@playwright/test";
import { createServer } from "node:http";
import type { Server } from "node:http";
import { readFile } from "node:fs/promises";
import { workspaceTest } from "./workspace-fixture";

const credential = "cog_fixture-key-for-loopback";
const badCredential = "cog_fixture-key-rejected";
const org = "org-fixture";
const issue = "https://github.com/acme/widgets/issues/42";

type Session = Record<string, unknown> & { session_id: string };
const vendor = {
  sessions: [] as Session[],
  messages: [] as { session: string; item: Record<string, unknown> }[],
  requests: [] as string[],
  bodies: [] as Record<string, unknown>[],
  server: undefined as Server | undefined,
};
const problem = (status: number, title: string, detail: string) => ({
  status,
  body: { type: "about:blank", title, status, detail },
});
function page(items: unknown[], after: string | null, first: string | null) {
  const start = Number(after ?? 0);
  const end = Math.min(start + Number(first ?? 100), items.length);
  return {
    items: items.slice(start, end),
    end_cursor: end < items.length ? String(end) : null,
    has_next_page: end < items.length,
    total: items.length,
  };
}
function answer(method: string, url: URL, body: Record<string, unknown>) {
  if (url.pathname === "/v3/self" && method === "GET")
    return {
      status: 200,
      body: {
        principal_type: "service_user",
        service_user_id: "su-1",
        service_user_name: "Fixture",
        org_id: null,
      },
    };
  const root = `/v3/organizations/${org}/sessions`;
  if (!url.pathname.startsWith(root))
    return problem(404, "Not Found", "No such organisation");
  const [id, tail] = url.pathname.slice(root.length).split("/").filter(Boolean);
  if (!id && method === "POST") {
    if (typeof body.prompt !== "string")
      return problem(422, "Unprocessable Entity", "prompt is required");
    const session: Session = {
      session_id: `devin-${vendor.sessions.length + 1}`,
      url: `https://app.devin.ai/sessions/devin-${vendor.sessions.length + 1}`,
      org_id: org,
      status: "new",
      title: body.title ?? null,
      tags: [],
      acus_consumed: 0,
      created_at: 1_780_000_000,
      updated_at: 1_780_000_000,
      pull_requests: [],
      origin: "api",
    };
    vendor.sessions.push(session);
    vendor.messages.push({
      session: session.session_id,
      item: {
        event_id: "event-1",
        source: "user",
        message: body.prompt,
        created_at: 1_780_000_000,
      },
    });
    return { status: 200, body: session };
  }
  if (!id && method === "GET") {
    // The organisation's list takes its filters under `qs[...]`; the flat form is refused.
    if (url.searchParams.has("first") || url.searchParams.has("after"))
      return problem(422, "Unprocessable Entity", "unexpected query parameter");
    return {
      status: 200,
      body: page(
        vendor.sessions,
        url.searchParams.get("qs[after]"),
        url.searchParams.get("qs[first]"),
      ),
    };
  }
  const session = vendor.sessions.find((item) => item.session_id === id);
  if (!session) return problem(404, "Not Found", "Session not found");
  if (!tail && method === "GET") return { status: 200, body: session };
  if (!tail && method === "DELETE") {
    session.status = "exit";
    session.status_detail = null;
    return { status: 200, body: session };
  }
  if (tail === "messages" && method === "GET")
    return {
      status: 200,
      body: page(
        vendor.messages
          .filter((message) => message.session === id)
          .map(({ item }) => item),
        url.searchParams.get("after"),
        url.searchParams.get("first"),
      ),
    };
  if (tail === "messages" && method === "POST") {
    if (typeof body.message !== "string")
      return problem(422, "Unprocessable Entity", "message is required");
    vendor.messages.push({
      session: id,
      item: {
        event_id: `event-${vendor.messages.length + 1}`,
        source: "user",
        message: body.message,
        created_at: 1_780_000_200,
      },
    });
    return { status: 200, body: session };
  }
  return problem(404, "Not Found", "No such route");
}
async function conformanceServer() {
  vendor.sessions = [
    {
      session_id: "devin-seeded",
      url: "https://app.devin.ai/sessions/devin-seeded",
      org_id: org,
      // A status this app does not know, and no ACU figure.
      status: "hibernating",
      title: "Started in Devin's web app",
      tags: [],
      created_at: 1_779_000_000,
      updated_at: 1_779_000_000,
      pull_requests: [],
    },
  ];
  vendor.messages = [];
  vendor.requests = [];
  vendor.bodies = [];
  const server = createServer(async (req, res) => {
    const parts = [];
    for await (const bytes of req) parts.push(Buffer.from(bytes));
    const text = Buffer.concat(parts).toString();
    const body = text ? (JSON.parse(text) as Record<string, unknown>) : {};
    const { status, body: payload } =
      req.headers.authorization !== `Bearer ${credential}`
        ? problem(
            401,
            "Unauthorized",
            `Invalid credential ${req.headers.authorization ?? ""}`,
          )
        : (vendor.requests.push(`${req.method} ${req.url}`),
          req.method !== "GET" && vendor.bodies.push(body),
          answer(req.method ?? "", new URL(req.url ?? "/", "http://x"), body));
    res.writeHead(status, { "content-type": "application/json" });
    res.end(JSON.stringify(payload));
  });
  await new Promise<void>((resolve) => server.listen(0, "127.0.0.1", resolve));
  const address = server.address();
  if (!address || typeof address === "string")
    throw Error("Conformance server did not bind");
  vendor.server = server;
  return `http://127.0.0.1:${address.port}`;
}

// The daemon's flags are read after `populate` ran, so the server's port can be added there.
const flags = ["--insecure-memory-secrets"];
const test = workspaceTest(
  async () => {
    flags.splice(
      1,
      Infinity,
      "--devin-test-endpoint",
      await conformanceServer(),
    );
  },
  undefined,
  false,
  { flags },
);
test.afterEach(() => {
  vendor.server?.closeAllConnections();
  vendor.server?.close();
});

async function addAccount(page: Page, alias: string, key: string) {
  const accounts = page.getByRole("region", {
    name: "API accounts",
    exact: true,
  });
  await accounts
    .getByRole("button", { name: "Add Account", exact: true })
    .click();
  const form = page.getByRole("dialog", { name: "Add Account", exact: true });
  await form.getByRole("button", { name: "Provider", exact: true }).click();
  await form.getByRole("option", { name: "Devin", exact: true }).click();
  await form.getByRole("textbox", { name: "Alias", exact: true }).fill(alias);
  // The base URL is fixed to Devin's documented host: the form offers no field for it.
  await expect(form.getByRole("textbox", { name: "Base URL" })).toHaveCount(0);
  await form.getByLabel("API key", { exact: true }).fill(key);
  await form
    .getByRole("textbox", { name: "Organisation ID", exact: true })
    .fill(org);
  await form.getByRole("button", { name: "Add Account", exact: true }).click();
  return accounts.getByRole("row", { name: new RegExp(alias) });
}

test("delegates a GitHub issue to Devin and follows the cloud session", async ({
  page,
  workspace,
}, info) => {
  expect(workspace).toBeTruthy();
  const frames: string[] = [];
  page.on("websocket", (socket) =>
    socket.on("framereceived", ({ payload }) =>
      frames.push(payload.toString()),
    ),
  );
  await page.reload();
  await expect(page.getByRole("tree")).toBeVisible();
  const activity = page.getByRole("navigation", { name: "Activity" });

  // A Devin API account: key to the credential store, organisation id from the user.
  await activity
    .getByRole("button", { name: "Subscription Stack", exact: true })
    .click();
  const account = await addAccount(page, "Team Devin", credential);
  await expect(account).toContainText("OK");
  await expect(account).toContainText("Principal type: service_user");
  await expect(account).toContainText(`organisation ${org}`);
  // A Devin account has no model list to open.
  await expect(account.getByRole("button", { name: "Models" })).toHaveCount(0);
  const rejected = await addAccount(page, "Rejected Devin", badCredential);
  await expect(rejected).toContainText("Authentication failed");
  await expect(rejected).toContainText("Invalid credential Bearer [redacted]");
  await rejected.getByRole("button", { name: "Delete", exact: true }).click();
  await page
    .getByRole("dialog", { name: /Delete Rejected Devin/ })
    .getByRole("button", { name: "Delete Account", exact: true })
    .click();
  await expect(rejected).toHaveCount(0);

  // The Devin view lists what the vendor lists, with its status as reported.
  await activity.getByRole("button", { name: "Agents", exact: true }).click();
  const agents = page.getByRole("region", { name: "Agents view" });
  await agents
    .getByRole("button", { name: "Devin Cloud", exact: true })
    .click();
  const devin = page.getByRole("region", { name: "Devin cloud", exact: true });
  await expect(devin).toContainText(
    "Sessions run in Devin's cloud, not on this machine.",
  );
  await expect(devin).toContainText("Remaining quota: Unavailable");
  const table = devin.getByRole("table", { name: "Devin sessions" });
  const seeded = table.getByRole("row", { name: /Started in Devin's web app/ });
  await expect(seeded).toContainText("unknown (hibernating)");
  await expect(seeded.getByRole("cell").nth(5)).toHaveText("Unavailable");
  await expect(seeded).toContainText("None reported");

  // Delegating an issue: the prompt is shown before anything is sent, the app says whose
  // access Devin needs, and the spend is confirmed against the named account.
  await devin
    .getByRole("button", { name: "New Session…", exact: true })
    .click();
  const form = page.getByRole("dialog", {
    name: "New Devin Session",
    exact: true,
  });
  await expect(form).toContainText(
    "Devin needs its own access to the repository, set up in Devin (its GitHub connection). This app does not grant Devin access to GitHub.",
  );
  const start = form.getByRole("button", {
    name: "Review and Start…",
    exact: true,
  });
  const url = form.getByRole("textbox", {
    name: "GitHub issue URL",
    exact: true,
  });
  await url.fill("https://github.com/acme/widgets/pull/42");
  await expect(form).toContainText("Enter a GitHub issue URL like");
  await expect(start).toBeDisabled();
  await url.fill(issue);
  const prompt = form.getByRole("textbox", {
    name: "Prompt sent to Devin",
    exact: true,
  });
  await expect(prompt).toHaveValue(
    `Resolve this GitHub issue and open a pull request with the fix: ${issue}`,
  );
  await prompt.fill(`Fix the crash described in ${issue} and add a test.`);
  await form
    .getByRole("textbox", { name: "Session title", exact: true })
    .fill("Fix #42");
  await page.screenshot({ path: "tmp/shots/devin-new-session.png" });
  await start.click();
  const confirm = page.getByRole("dialog", { name: "Start a Devin session?" });
  await expect(confirm).toContainText(
    'This spends the Devin allowance of the account "Team Devin".',
  );
  await expect(confirm.getByLabel("Prompt to send")).toHaveText(
    `Fix the crash described in ${issue} and add a test.`,
  );
  expect(vendor.bodies).toEqual([]);
  await confirm
    .getByRole("button", { name: "Start Session", exact: true })
    .click();
  await expect(form).toBeHidden();
  expect(vendor.bodies).toEqual([
    {
      prompt: `Fix the crash described in ${issue} and add a test.`,
      title: "Fix #42",
    },
  ]);

  // The detail view: status as the vendor reports it, then what polling brings.
  const detail = devin.getByRole("region", { name: "Devin session Fix #42" });
  const facts = detail.getByLabel("Devin session details");
  await expect(facts).toContainText("Created");
  await expect(facts).toContainText("Devin cloud");
  await expect(
    detail.getByRole("list", { name: "Devin messages" }),
  ).toContainText(`Fix the crash described in ${issue} and add a test.`);
  const created = vendor.sessions[1];
  Object.assign(created, {
    status: "running",
    status_detail: "waiting_for_user",
    acus_consumed: 2.5,
    updated_at: 1_780_000_100,
    pull_requests: [
      { pr_url: "https://github.com/acme/widgets/pull/43", pr_state: "open" },
    ],
    structured_output: { tests: "passing" },
  });
  vendor.messages.push({
    session: created.session_id,
    item: {
      event_id: "event-devin",
      source: "devin",
      message: "Which branch should the fix target?",
      created_at: 1_780_000_100,
    },
  });
  // Waiting for the user's input is not an approval request: the vendor's words are shown.
  await expect(facts).toContainText("running · waiting_for_user");
  await expect(facts).toContainText("2.5 (reported by Devin)");
  await expect(
    facts.getByRole("button", { name: "acme/widgets/pull/43" }),
  ).toBeVisible();
  await expect(facts).toContainText("open");
  await expect(
    detail.getByRole("list", { name: "Devin messages" }),
  ).toContainText("Which branch should the fix target?");
  await expect(detail.getByLabel("Structured output")).toContainText(
    '"tests": "passing"',
  );
  await devin.getByRole("button", { name: "Refresh", exact: true }).click();
  const row = table.getByRole("row", { name: /Fix #42/ });
  await expect(row).toContainText("running · waiting_for_user");
  await expect(row.getByRole("button", { name: "Following" })).toBeVisible();
  // A followed session is a row of the IDE session list, below the virtualised agent
  // sessions, which keep their space.
  await expect(agents.getByRole("button", { name: /Fix #42/ })).toBeVisible();
  const sessionList = await agents
    .getByRole("tree", { name: "Sessions" })
    .boundingBox();
  expect(sessionList?.height ?? 0).toBeGreaterThan(100);
  await expect(devin).toContainText(
    "ACUs consumed by followed sessions: 2.5 (reported by Devin)",
  );

  await detail
    .getByRole("textbox", { name: "Message to Devin" })
    .fill("Target main.");
  await detail.getByRole("button", { name: "Send", exact: true }).click();
  await expect(
    detail.getByRole("list", { name: "Devin messages" }),
  ).toContainText("Target main.");
  expect(vendor.bodies[1]).toEqual({ message: "Target main." });

  // The unified session list shows the cloud session with where it runs.
  created.status_detail = "working";
  const listed = agents.getByRole("button", { name: /Fix #42/ });
  await expect(listed).toContainText("Devin · Devin cloud · Running");
  await page.screenshot({ path: "tmp/shots/devin-cloud.png" });

  // A session started elsewhere can be followed, and is then polled too.
  await seeded.getByRole("button", { name: "Follow", exact: true }).click();
  await expect(seeded.getByRole("button", { name: "Following" })).toBeVisible();
  await expect(
    agents.getByRole("button", { name: /Started in Devin's web app/ }),
  ).toContainText("unknown (hibernating)");

  // Terminating asks first and shows what the vendor then reports.
  await detail.getByRole("button", { name: "Terminate…", exact: true }).click();
  await page
    .getByRole("dialog", { name: "Terminate Fix #42?" })
    .getByRole("button", { name: "Terminate Session", exact: true })
    .click();
  await expect(facts).toContainText("exit");
  await expect(
    detail.getByRole("button", { name: "Terminate…", exact: true }),
  ).toBeDisabled();
  expect(vendor.requests).toContain(
    `DELETE /v3/organizations/${org}/sessions/devin-2`,
  );
  expect(vendor.requests).toContain(
    `GET /v3/organizations/${org}/sessions?qs%5Bfirst%5D=20`,
  );

  // The key reaches the vendor and nothing else: no page text, no RPC frame, no log line.
  expect(await page.content()).not.toContain(credential);
  expect(await page.content()).not.toContain(badCredential);
  expect(frames.length).toBeGreaterThan(0);
  expect(frames.join("\n")).not.toContain(credential);
  expect(frames.join("\n")).not.toContain(badCredential);
  const log = await readFile(`tmp/m4a-daemon-${info.testId}.log`, "utf8");
  expect(log).toContain("Devin API requests go to the test endpoint");
  expect(log).not.toContain(credential);
  expect(log).not.toContain(badCredential);
});
