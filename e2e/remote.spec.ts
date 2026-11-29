import { createHash, randomBytes } from "node:crypto";
import { chooseOption } from "./select";
import { expect } from "@playwright/test";
import type { Page } from "@playwright/test";
import { createServer } from "node:http";
import { once } from "node:events";
import { mkdir, readFile, writeFile } from "node:fs/promises";
import { join, resolve } from "node:path";
import { workspaceTest } from "./workspace-fixture";
import { unavailableSshFixture } from "./tools";
import { highPort, PrivateSshd } from "./sshdFixture";

const test = workspaceTest(
  async (root) => writeFile(join(root, "README.md"), "# Local workspace\n"),
  undefined,
  false,
  { flags: ["--helper-binary", resolve("target/release/viscosityd")] },
);
const missingSsh = unavailableSshFixture();
test.skip(!!missingSsh, missingSsh ?? "");

type Fixture = { port: number; username: string; key: string };
async function createProfile(
  page: Page,
  sshd: Fixture,
  name: string,
  directory?: string,
) {
  await page
    .getByRole("button", { name: "Remote Servers", exact: true })
    .click();
  await page
    .getByRole("region", { name: "Remote Servers" })
    .getByRole("button", { name: "Add", exact: true })
    .click();
  const form = page.getByRole("dialog", { name: "Add Server" });
  await form.getByLabel("Name", { exact: true }).fill(name);
  await form.getByLabel("Host", { exact: true }).fill("127.0.0.1");
  await form.getByLabel("Port", { exact: true }).fill(String(sshd.port));
  await form.getByLabel("Username", { exact: true }).fill(sshd.username);
  await chooseOption(form.getByLabel("Authentication"), "Private key");
  await form.getByLabel("Private key file").fill(sshd.key);
  if (directory) await form.getByLabel("Default directory").fill(directory);
  await form.getByRole("button", { name: "Save Server" }).click();
  await expect(page.getByRole("heading", { name, exact: true })).toBeVisible();
}
async function trust(page: Page, fingerprint: string, screenshot?: string) {
  await page.getByRole("button", { name: "Connect", exact: true }).click();
  const dialog = page.getByRole("dialog", { name: "Unknown SSH host key" });
  await expect(dialog).toContainText(fingerprint);
  if (screenshot) await page.screenshot({ path: screenshot });
  await dialog.getByRole("button", { name: "Trust and Connect" }).click();
  await expect(page.getByRole("heading", { name: "Overview" })).toBeVisible({
    timeout: 15_000,
  });
}
async function forward(page: Page, label: string, port: number) {
  await page.getByRole("textbox", { name: "Label", exact: true }).fill(label);
  await page
    .getByRole("spinbutton", { name: "Remote port", exact: true })
    .fill(String(port));
  await page.getByRole("button", { name: "Add Forward", exact: true }).click();
  return page.getByRole("row").filter({ hasText: label });
}

test("trusts a private SSH host, uses channels and opens the helper workspace", async ({
  page,
  workspace,
}) => {
  test.setTimeout(100_000);
  const raw = process.env.P4_SSHD;
  if (!raw) throw Error("Private SSH fixture is missing");
  const sshd = JSON.parse(raw) as Fixture & {
    home: string;
    fingerprint: string;
  };
  const directory = join(sshd.home, "browser-workspace");
  await mkdir(directory);
  const file = join(directory, "remote.txt");
  await writeFile(file, "hello from the private server\n");
  const http = createServer((_req, res) =>
    res.end("from the SSH fixture"),
  ).listen(0, "127.0.0.1");
  await once(http, "listening");
  try {
    const address = http.address();
    if (!address || typeof address === "string")
      throw Error("No fixture HTTP port");
    await page.getByText("README.md", { exact: true }).dblclick();
    await expect(
      page.getByRole("tab", { name: "README.md", exact: true }),
    ).toBeVisible();
    await createProfile(page, sshd, "Private Loopback", directory);
    await trust(page, sshd.fingerprint, "tmp/shots/p4-hostkey.png");
    const { hostname, machine } = await import("node:os");
    await expect(
      page.getByText(hostname(), { exact: true }).first(),
    ).toBeVisible();
    await expect(
      page.getByText(machine(), { exact: true }).first(),
    ).toBeVisible();
    await page
      .getByRole("button", { name: "Open Remote Terminal", exact: true })
      .click();
    const remoteTerminal = page.getByRole("region", {
      name: "Remote terminal panel",
    });
    const input = remoteTerminal.getByRole("textbox", {
      name: "Terminal input",
    });
    await input.focus();
    await page.keyboard.type(
      `IFS= read -r remote_input; printf '%s' "$remote_input" | sha256sum`,
      { delay: 0 },
    );
    await page.keyboard.press("Enter");
    const payload = randomBytes(100).toString("hex");
    const expected = createHash("sha256").update(payload).digest("hex");
    await page.keyboard.type(payload, { delay: 0 });
    await page.keyboard.press("Enter");
    await expect(remoteTerminal.locator(".xterm-rows")).toContainText(expected);
    await remoteTerminal
      .getByRole("button", { name: "Close Private Loopback: shell" })
      .click();
    await expect(
      await forward(page, "Fixture HTTP", address.port),
    ).toContainText("Active");
    const unavailable = await forward(page, "Closed port", await highPort());
    await expect(unavailable).toContainText("Unreachable");
    await expect(unavailable).toContainText(
      /ConnectFailed|connect failed|channel/i,
    );
    await page.screenshot({ path: "tmp/shots/p4-server.png" });
    await page
      .getByRole("button", { name: "Install Helper…", exact: true })
      .click();
    const consent = page.getByRole("dialog", { name: "Install Helper?" });
    await expect(consent).toContainText("bytes");
    await expect(consent).toContainText(".viscosity-code/bin/viscosityd-");
    await consent
      .getByRole("button", { name: "Install Helper", exact: true })
      .click();
    const open = page.getByRole("button", {
      name: "Open Remote Workspace",
      exact: true,
    });
    await expect(open).toBeEnabled({ timeout: 35_000 });
    await open.click();
    const indicator = page.getByRole("button", { name: "⇄ Private Loopback" });
    await expect(indicator).toBeVisible({ timeout: 30_000 });
    await expect(
      page.getByRole("button", { name: "Remote Servers", exact: true }),
    ).toHaveCount(0);
    await page
      .getByRole("navigation", { name: "Views" })
      .getByRole("button", { name: "Files", exact: true })
      .click();
    await page.getByText("remote.txt", { exact: true }).dblclick();
    await expect(page.locator(".monaco-editor .view-lines")).toContainText(
      "hello from the private server",
    );
    await page.keyboard.press("Control+End");
    await page.keyboard.type("saved through SSH");
    await page.keyboard.press("Control+s");
    await expect
      .poll(() => readFile(file, "utf8"))
      .toContain("saved through SSH");
    await page.keyboard.press("Control+`");
    const helperTerminal = page.getByRole("region", { name: "Terminal panel" });
    await helperTerminal
      .getByRole("textbox", { name: "Terminal input" })
      .focus();
    await page.keyboard.type("echo helper-$((40+2))");
    await page.keyboard.press("Enter");
    await expect(helperTerminal.locator(".xterm-rows")).toContainText(
      "helper-42",
    );
    await page.screenshot({ path: "tmp/shots/p4-remote-window.png" });
    await indicator.click();
    await page
      .getByRole("menuitem", { name: "Close Remote Connection" })
      .click();
    await expect(
      page.getByRole("tab", { name: "README.md", exact: true }),
    ).toBeVisible({ timeout: 20_000 });
    await expect(indicator).toHaveCount(0);
    await expect
      .poll(() => readFile(join(workspace, "README.md"), "utf8"))
      .toBe("# Local workspace\n");
  } finally {
    http.closeAllConnections();
    await new Promise<void>((done) => http.close(() => done()));
  }
});

test("refuses a private sshd after its host key changes", async ({
  page,
  workspace,
}) => {
  const fixture = await PrivateSshd.create(join(workspace, "rotating-sshd"));
  try {
    await createProfile(page, fixture, "Rotating Host");
    const original = await fixture.fingerprint();
    await trust(page, original);
    await page.getByRole("button", { name: "Disconnect", exact: true }).click();
    await expect(
      page.getByRole("button", { name: "Connect", exact: true }),
    ).toBeVisible();
    await fixture.start(true);
    await page.getByRole("button", { name: "Connect", exact: true }).click();
    const warning = page
      .getByRole("alert")
      .filter({ hasText: "SSH host key changed" });
    await expect(warning).toContainText(original);
    await expect(warning).toContainText(await fixture.fingerprint(true));
    await expect(
      warning.getByRole("button", { name: "Forget Stored Key…" }),
    ).toBeVisible();
    await expect(page.getByRole("heading", { name: "Overview" })).toHaveCount(
      0,
    );
    await page.screenshot({ path: "tmp/shots/p4-mismatch.png" });
  } finally {
    await fixture.stop();
  }
});
