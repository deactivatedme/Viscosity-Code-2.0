import { invoke } from "@tauri-apps/api/core";
import { isSettingKey, validSetting } from "../features/settings/registry";
import { getSetting, setSetting } from "../features/settings/settingsStore";
import { listCommands, registerCommand, runCommand } from "../shell/commands";
import { runSmokePlan } from "./plan";

function rpc<T>(method: string, params: object): Promise<T> {
  return invoke("rpc", { method, params });
}
function snapshot() {
  const collect = (window as Window & { __vcSmoke?: () => object }).__vcSmoke;
  if (!collect) throw new Error("Smoke diagnostics were not initialized");
  return collect();
}

async function poll<T>(
  probe: () => T | Promise<T>,
  signal: AbortSignal,
): Promise<NonNullable<T>> {
  for (;;) {
    signal.throwIfAborted();
    const value = await probe();
    if (value) return value;
    await new Promise((done) => setTimeout(done, 35));
  }
}

function matching<T extends HTMLElement>(selector: string) {
  return [...document.querySelectorAll<T>(selector)].filter(
    (node) =>
      node.getClientRects().length > 0 &&
      getComputedStyle(node).visibility !== "hidden",
  );
}

function visible<T extends HTMLElement>(selector: string) {
  return matching<T>(selector)[0];
}

async function command(id: string, signal: AbortSignal) {
  await poll(
    () =>
      listCommands().some((item) => item.id === id && (item.when?.() ?? true)),
    signal,
  );
  await runCommand(id);
}

async function updateSetting(value: unknown, signal: AbortSignal) {
  if (!Array.isArray(value) || value.length !== 2)
    throw new Error("Expected a setting key and value");
  const [key, next]: unknown[] = value;
  if (typeof key !== "string" || !isSettingKey(key) || !validSetting(key, next))
    throw new Error(`Invalid smoke setting: ${String(key)}`);
  if (key === "appearance.femboyMode") {
    if (getSetting(key) !== next)
      await command("appearance.toggleFemboyMode", signal);
    return;
  }
  // Only register the setter while running the opted-in desktop plan.
  const id = "smoke.setSetting";
  const unregister = registerCommand({
    id,
    title: "Apply smoke setting",
    category: "Desktop smoke",
    hidden: true,
    run: () => setSetting(key, next),
  });
  try {
    await command(id, signal);
  } finally {
    unregister();
  }
}

function type(target: HTMLElement, value: string) {
  target.focus();
  if (!target.matches(":focus")) throw new Error("Unable to focus smoke input");
  for (const part of value.split(/(\r)/)) {
    if (!part) continue;
    if (part === "\r") {
      target.dispatchEvent(
        new KeyboardEvent("keydown", {
          key: "Enter",
          code: "Enter",
          keyCode: 13,
          bubbles: true,
          cancelable: true,
        }),
      );
    } else if (!document.execCommand("insertText", false, part)) {
      throw new Error("The webview rejected DOM text insertion");
    }
  }
}

export async function startDesktopSmoke(plan: unknown) {
  try {
    await runSmokePlan(plan, async ({ action, value, selector }, signal) => {
      if (action === "setSetting") return updateSetting(value, signal);
      if (typeof value !== "string" || !value)
        throw new Error(`Expected a nonempty string for ${action}`);
      switch (action) {
        case "command":
          return command(value, signal);
        case "click":
          (await poll(() => visible(value), signal)).click();
          return;
        case "clickIfVisible":
          visible(value)?.click();
          return;
        case "openFile":
          (
            await poll(
              () =>
                visible(
                  `[role="treeitem"]:has([title="${CSS.escape(value)}"])`,
                ),
              signal,
            )
          ).click();
          return;
        case "typeInEditor":
        case "typeInTerminal":
        case "typeInChat": {
          const input = {
            typeInEditor: ".monaco-editor textarea",
            typeInTerminal: ".xterm-helper-textarea",
            typeInChat: 'textarea[placeholder="How can I help you today?"]',
          }[action];
          const target = await poll(
            () => visible<HTMLTextAreaElement>(input),
            signal,
          );
          if (target.disabled || target.readOnly)
            throw new Error("Smoke input is disabled or read-only");
          type(target, value);
          return;
        }
        case "waitForSelector":
          await poll(() => visible(value), signal);
          return;
        case "waitForText":
          await poll(
            () =>
              selector
                ? matching(selector).some((node) =>
                    node.innerText.replaceAll("\u00a0", " ").includes(value),
                  )
                : document.body.innerText
                    .replaceAll("\u00a0", " ")
                    .includes(value),
            signal,
          );
          return;
        case "mark":
          await document.fonts.ready;
          await rpc("host.smokeMark", { mark: value, diagnostics: snapshot() });
          await poll(
            () => rpc<boolean>("host.smokeDone", { mark: value }),
            signal,
          );
      }
    });
  } catch (error) {
    console.error(error);
    await rpc("host.smokeFailure", { message: String(error) });
  }
}
