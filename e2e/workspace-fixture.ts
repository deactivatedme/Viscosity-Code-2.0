import type { BrowserProfile } from "./daemon";
import { wsConnection } from "../src/host/wsConnection";
import { test as base, expect, type Page } from "@playwright/test";
import { mkdir, mkdtemp } from "node:fs/promises";
import { join, resolve } from "node:path";
import { cleanupFixture } from "./cleanup";
import { ideInk, startDaemon, stop } from "./daemon";

export async function submitFolderPath(page: Page, root: string) {
  const dialog = page.getByRole("dialog", { name: "Folder path on host" });
  const input = dialog.getByRole("textbox", { name: "Folder path on host" });
  await input.fill(root);
  await input.press("Enter");
  // The new workspace can render before its dialog finishes persisting and
  // closes. Global shortcuts are suppressed while that dialog is open.
  await expect(dialog).toBeHidden();
}

export function workspaceTest(
  populate: (root: string) => Promise<unknown>,
  configure?: (connection: {
    endpoint: string;
    token: string;
    root: string;
  }) => Promise<void>,
  realCli = false,
  extras: {
    env?: NodeJS.ProcessEnv;
    flags?: string[];
    profile?: BrowserProfile | null;
  } = {},
) {
  return base.extend<{ workspace: string }>({
    workspace: async ({ page }, provide, info) => {
      const profile = extras.profile === undefined ? ideInk : extras.profile;
      const chat = profile?.layout !== "ide";
      const tmp = resolve("tmp");
      const dir = await mkdtemp(join(tmp, "m4a-e2e-"));
      const root = join(dir, "workspace");
      let daemon: Awaited<ReturnType<typeof startDaemon>> | undefined;
      try {
        await mkdir(root);
        await mkdir(join(dir, "xdg-data"));
        await populate(root);
        daemon = await startDaemon(
          root,
          join(dir, "data"),
          join(tmp, `m4a-daemon-${info.testId}.log`),
          {
            ...(realCli ? {} : { HOME: dir }),
            XDG_DATA_HOME: join(dir, "xdg-data"),
            SHELL: "/bin/sh",
            ...extras.env,
          },
          extras.flags,
          profile,
        );
        const { endpoint, token } = daemon;
        const settings = wsConnection(endpoint, token);
        try {
          await settings.call("settings.set", {
            scope: "user",
            key: "agents.acp.overrides",
            value: {
              "claude-acp": join(dir, "absent-claude-acp"),
              "codex-acp": join(dir, "absent-codex-acp"),
              "devin-acp": join(dir, "absent-devin"),
            },
          });
          await settings.call("settings.set", {
            scope: "user",
            key: "agents.showCliIntegrations",
            value: true,
          });
        } finally {
          settings.close();
        }
        await configure?.({ endpoint, token, root });
        await page.goto(`/#${new URLSearchParams({ host: endpoint, token })}`);
        await expect(
          page.getByRole("heading", {
            name: chat ? /Good (morning|afternoon|evening)/ : "Viscosity Code",
          }),
        ).toBeVisible();
        await page.keyboard.press("Control+O");
        await submitFolderPath(page, root);
        const ready = chat
          ? page.getByRole("textbox", { name: "How can I help you today?" })
          : page.getByRole("tree");
        await expect(ready).toBeVisible();
        await provide(root);
      } finally {
        const child = daemon?.processHandle;
        await cleanupFixture(dir, [
          { label: "close page", run: () => page.close() },
          ...(child
            ? [
                {
                  label: `stop viscosityd (PID ${child.pid})`,
                  run: () => stop(child),
                },
              ]
            : []),
        ]);
      }
    },
  });
}
