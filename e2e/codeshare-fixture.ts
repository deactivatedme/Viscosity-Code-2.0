// Codeshare end to end: two daemons (host and guest) and the real relay binary, each UI
// in its own browser context.
import { expect } from "@playwright/test";
import type { Browser, BrowserContext, Page } from "@playwright/test";
import { spawn } from "node:child_process";
import type { ChildProcess } from "node:child_process";
import { once } from "node:events";
import { createWriteStream } from "node:fs";
import { mkdir, mkdtemp } from "node:fs/promises";
import { join, resolve } from "node:path";
import { createInterface } from "node:readline";
import { cleanupFixture } from "./cleanup";
import { startDaemon, stop } from "./daemon";
import type { BrowserProfile } from "./daemon";
import { submitFolderPath } from "./workspace-fixture";

export const monoDark: BrowserProfile = { layout: "ide", theme: "mono-dark" };

export async function startRelay(log: string) {
  const child = spawn(
    resolve("target/debug/viscosity-relay"),
    ["--listen", "127.0.0.1:0"],
    {
      stdio: ["ignore", "pipe", "pipe"],
    },
  );
  child.stderr.pipe(createWriteStream(log));
  const lines = createInterface({ input: child.stdout });
  const [line] = await Promise.race([
    once(lines, "line", { signal: AbortSignal.timeout(10_000) }),
    once(child, "exit").then(([code]) => {
      throw new Error(`Relay exited before listening (${code})`);
    }),
  ]);
  const announced = JSON.parse(String(line)) as { type: string; url: string };
  if (announced.type !== "listening")
    throw new Error("Relay did not announce its URL");
  return { child, url: announced.url };
}

export interface Pair {
  root: string;
  relayUrl: string;
  owner: Page;
  guest: Page;
  guestContext: BrowserContext;
  hostEndpoint: { endpoint: string; token: string };
  guestEndpoint: { endpoint: string; token: string };
  cleanup(): Promise<void>;
}

/** Host daemon with `root` open in `owner`, guest daemon in a second browser context. */
export async function pair(
  browser: Browser,
  owner: Page,
  name: string,
  populate: (root: string) => Promise<unknown>,
  env: NodeJS.ProcessEnv = {},
): Promise<Pair> {
  const dir = await mkdtemp(join(resolve("tmp"), `codeshare-${name}-`));
  const root = join(dir, "workspace");
  const guestRoot = join(dir, "guest-home");
  const children: ChildProcess[] = [];
  let guestContext: BrowserContext | undefined;
  const cleanup = () =>
    cleanupFixture(dir, [
      ...(guestContext
        ? [
            {
              label: "close guest context",
              run: () => guestContext?.close() ?? Promise.resolve(),
            },
          ]
        : []),
      ...children.map((child) => ({
        label: `stop PID ${child.pid}`,
        run: () => stop(child),
      })),
    ]);
  try {
    await mkdir(root);
    await mkdir(guestRoot);
    await populate(root);
    const relay = await startRelay(resolve(`tmp/codeshare-${name}-relay.log`));
    children.push(relay.child);
    const flags = ["--insecure-memory-secrets"];
    const host = await startDaemon(
      root,
      join(dir, "host-data"),
      resolve(`tmp/codeshare-${name}-host.log`),
      { HOME: dir, SHELL: "/bin/sh", ...env },
      flags,
      monoDark,
    );
    children.push(host.processHandle);
    const guest = await startDaemon(
      guestRoot,
      join(dir, "guest-data"),
      resolve(`tmp/codeshare-${name}-guest.log`),
      { HOME: guestRoot, SHELL: "/bin/sh" },
      flags,
      monoDark,
    );
    children.push(guest.processHandle);
    owner.on("pageerror", (error) =>
      console.log(`[owner pageerror] ${error.message}\n${error.stack}`),
    );
    owner.on("console", (message) => {
      if (message.type() === "error")
        console.log(`[owner console] ${message.text()}`);
    });
    await owner.setViewportSize({ width: 1280, height: 800 });
    await owner.goto(
      `/#${new URLSearchParams({ host: host.endpoint, token: host.token })}`,
    );
    await expect(
      owner.getByRole("heading", { name: "Viscosity Code" }),
    ).toBeVisible();
    await owner.keyboard.press("Control+O");
    await submitFolderPath(owner, root);
    await expect(owner.getByRole("tree")).toBeVisible();
    guestContext = await browser.newContext({
      viewport: { width: 1280, height: 800 },
    });
    const guestPage = await guestContext.newPage();
    guestPage.on("pageerror", (error) =>
      console.log(`[guest pageerror] ${error.message}\n${error.stack}`),
    );
    guestPage.on("console", (message) => {
      if (message.type() === "error")
        console.log(`[guest console] ${message.text()}`);
    });
    await guestPage.goto(
      `/#${new URLSearchParams({ host: guest.endpoint, token: guest.token })}`,
    );
    await expect(
      guestPage.getByRole("heading", { name: "Viscosity Code" }),
    ).toBeVisible();
    return {
      root,
      relayUrl: relay.url,
      owner,
      guest: guestPage,
      guestContext,
      hostEndpoint: host,
      guestEndpoint: guest,
      cleanup,
    };
  } catch (error) {
    await cleanup();
    throw error;
  }
}

export async function startSharing(
  owner: Page,
  relayUrl: string,
  options: { shot?: boolean; terminal?: boolean } = {},
) {
  await owner.getByRole("button", { name: "Share this folder" }).click();
  const popover = owner.getByRole("dialog", { name: "Codeshare" });
  await popover.getByRole("textbox", { name: "Your name" }).fill("Ada");
  await popover.getByRole("button", { name: "Relay", exact: true }).click();
  await popover.getByRole("textbox", { name: "Relay URL" }).fill(relayUrl);
  if (options.shot)
    await owner.screenshot({ path: "tmp/shots/share-start-popover.png" });
  await popover.getByRole("button", { name: "Start Sharing" }).click();
  await expect(popover.getByRole("heading", { name: "Sharing" })).toBeVisible();
  await popover.getByRole("button", { name: "Create Invite" }).click();
  const code = popover.locator("[data-invite-code]");
  await expect(code).toBeVisible();
  if (options.shot)
    await owner.screenshot({ path: "tmp/shots/share-invite.png" });
  const invite = (await code.textContent()) ?? "";
  expect(invite).toMatch(/^vcs1:/);
  await popover.getByRole("button", { name: "Done" }).click();
  await owner.keyboard.press("Escape");
  return invite;
}

export async function joinAsGuest(
  owner: Page,
  guest: Page,
  invite: string,
  options: { shot?: boolean } = {},
) {
  await guest.getByRole("button", { name: "Join a session" }).click();
  const dialog = guest.getByRole("dialog", {
    name: "Join a Codeshare session",
  });
  await dialog.getByRole("textbox", { name: "Invite code" }).fill(invite);
  await dialog.getByRole("textbox", { name: "Your name" }).fill("Grace");
  if (options.shot)
    await guest.screenshot({ path: "tmp/shots/share-join-dialog.png" });
  await dialog.getByRole("button", { name: "Join", exact: true }).click();
  await expect(dialog.getByText("Waiting for Ada to accept…")).toBeVisible();
  const request = owner.locator('[data-join-request="Grace"]');
  await expect(request).toBeVisible();
  const fingerprint = await dialog.locator("[data-fingerprint]").textContent();
  await expect(request).toContainText(fingerprint ?? "missing");
  if (options.shot)
    await owner.screenshot({ path: "tmp/shots/share-join-request.png" });
  await request.getByRole("button", { name: "Accept" }).click();
  await expect(
    guest.getByRole("button", { name: "Codeshare with Ada" }),
  ).toBeVisible();
  await owner.keyboard.press("Escape");
}

/** Visible editor text, with Monaco's non-breaking spaces normalised. */
export async function editorText(page: Page) {
  const text = await page
    .locator(".monaco-editor .view-lines")
    .first()
    .innerText();
  return text.replace(/\u00a0/g, " ");
}
