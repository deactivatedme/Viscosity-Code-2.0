import { invoke } from "@tauri-apps/api/core";
import {
  isSettingKey,
  registry,
  validSetting,
} from "../features/settings/registry";
import { getSetting, setSetting } from "../features/settings/settingsStore";
import { listCommands, registerCommand, runCommand } from "../shell/commands";
import { editorStore, loadMonaco } from "../features/editor/documents";
import type { EditorSession } from "../features/editor/EditorSession";
import { gitStore } from "../features/git/GitSession";
import type { TerminalSession } from "../features/terminal/TerminalSession";
import { workspaceStore } from "../features/workspace/workspaceStore";
import { HostError, type HostConnection } from "../host/connection";
import { animationEnabled, reducedMotion } from "../features/background/motion";
import { runSmokeStates, type Step } from "./plan";

interface SmokeServices {
  host: HostConnection;
  editor(): EditorSession | undefined;
  terminal(): TerminalSession | undefined;
}

function rpc<T>(method: string, params: object): Promise<T> {
  return invoke("rpc", { method, params });
}
function snapshot() {
  const collect = (
    window as Window & {
      __vcSmoke?: () => { errors: { message?: string; resource?: string }[] };
    }
  ).__vcSmoke;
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
    signal.throwIfAborted();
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

function backgroundFacts() {
  const settings = Object.fromEntries(
    Object.keys(registry)
      .filter(isSettingKey)
      .filter((key) => key.startsWith("background."))
      .map((key) => [key, getSetting(key)]),
  );
  const motion = getSetting("appearance.motion");
  const systemReduced = reducedMotion();
  const canvas = document.querySelector<HTMLCanvasElement>(
    "canvas[data-animation]",
  );
  const context = canvas?.getContext("2d");
  const rows =
    canvas && context && canvas.width ? Math.min(16, canvas.height) : 0;
  let nonTransparentPixels = 0;
  if (canvas && context && rows) {
    for (let i = 0; i < rows; i++) {
      const y = Math.floor(((i + 0.5) / rows) * canvas.height);
      const data = context.getImageData(0, y, canvas.width, 1).data;
      for (let alpha = 3; alpha < data.length; alpha += 4)
        if (data[alpha]) nonTransparentPixels++;
    }
  }
  return {
    settings,
    motion,
    systemReducedMotion: systemReduced,
    motionOff: !animationEnabled(motion, systemReduced),
    documentHidden: document.hidden,
    canvasExists: !!canvas,
    canvasSize: canvas ? [canvas.width, canvas.height] : null,
    sampledRows: rows,
    nonTransparentPixels: rows ? nonTransparentPixels : null,
  };
}

async function facts(services: SmokeServices, fixture: string) {
  const workspace = workspaceStore.getState().workspace;
  const session = services.editor();
  const path =
    workspace && session
      ? [workspace.rootPath, fixture].join(session.pathSeparator)
      : null;
  const documentState = path
    ? editorStore.getState().documents.get(path)
    : undefined;
  const loadState = documentState?.loadState;
  const loadError = typeof loadState === "object" ? loadState.error : null;
  const view = session?.activeView;
  const surface = view?.getDomNode();
  const lines = surface?.querySelector(".view-lines");
  const renderedLines = lines?.querySelectorAll(".view-line");
  const monaco = view ? await loadMonaco() : null;
  const readOnly =
    monaco && view ? view.getOption(monaco.editor.EditorOption.readOnly) : null;
  const editContext =
    monaco && view
      ? view.getOption(monaco.editor.EditorOption.effectiveEditContext)
      : null;
  const terminal = services.terminal();
  const row = visible(".xterm-rows > div");
  const git = gitStore.getState();
  const fixtureRead = path
    ? await services.host.call("fs.readFile", { path }).then(
        () => ({ ok: true }),
        (error: unknown) => ({ ok: false, code: HostError.from(error).code }),
      )
    : null;
  return {
    files: {
      root: workspace?.rootPath ?? null,
      explorerRows: document.querySelectorAll(
        '[aria-labelledby="explorer-heading"] [role="treeitem"]',
      ).length,
      fixtureRead,
    },
    editor: {
      loadState: loadError ? "error" : (loadState ?? "not_open"),
      modelReadOnly: view?.getModel() ? readOnly : null,
      readOnlyReason:
        loadError?.message ?? (readOnly ? "Read-only editor option" : null),
      loadErrorCode: loadError?.code ?? null,
      readOnly,
      editContext,
      fontPx: lines ? parseFloat(getComputedStyle(lines).fontSize) : null,
      renderedLines: renderedLines?.length ?? 0,
      firstLine: renderedLines?.[0]?.textContent ?? null,
    },
    terminal: {
      program: terminal?.activeProgram ?? null,
      spawnError: terminal?.lastSpawnError
        ? {
            code: terminal.lastSpawnError.code,
            message: terminal.lastSpawnError.message,
          }
        : null,
      rowHeight: row?.getBoundingClientRect().height ?? null,
      ...terminal?.activeView?.bufferSummary(),
    },
    sourceControl: {
      detected: git.info?.isRepo ?? null,
      error: git.error ?? null,
    },
  };
}

async function perform(
  { action, value, selector }: Step,
  signal: AbortSignal,
  services: SmokeServices,
) {
  if (action === "setSetting") return updateSetting(value, signal);
  if (action === "delayMs") {
    if (
      typeof value !== "number" ||
      !Number.isInteger(value) ||
      value < 0 ||
      value > 10_000
    )
      throw new Error("Expected a smoke delay in milliseconds (0–10000)");
    await new Promise<void>((done) => {
      const timer = setTimeout(done, value);
      signal.addEventListener("abort", () => clearTimeout(timer), {
        once: true,
      });
    });
    return;
  }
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
            visible(`[role="treeitem"]:has([title="${CSS.escape(value)}"])`),
          signal,
        )
      ).click();
      return;
    case "typeInEditor": {
      const view = await poll(() => services.editor()?.activeView, signal);
      const monaco = await loadMonaco();
      signal.throwIfAborted();
      if (view.getOption(monaco.editor.EditorOption.readOnly))
        throw new Error("Monaco editor is read-only");
      view.focus();
      view.trigger("smoke", "type", { text: value });
      return;
    }
    case "typeInTerminal": {
      const view = await poll(() => {
        const terminal = services.terminal();
        if (terminal?.lastSpawnError) throw terminal.lastSpawnError;
        return terminal?.activeView;
      }, signal);
      view.focus();
      view.input(value);
      return;
    }
    case "typeInChat": {
      const target = await poll(
        () =>
          visible<HTMLTextAreaElement>(
            'textarea[placeholder="How can I help you today?"]',
          ),
        signal,
      );
      if (target.disabled || target.readOnly)
        throw new Error("Chat composer is disabled or read-only");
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
            : document.body.innerText.replaceAll("\u00a0", " ").includes(value),
        signal,
      );
      return;
  }
}

export async function startDesktopSmoke(
  plan: unknown,
  services: SmokeServices,
) {
  try {
    if (
      !plan ||
      typeof plan !== "object" ||
      !("states" in plan) ||
      !("fixtureFile" in plan) ||
      typeof plan.fixtureFile !== "string"
    )
      throw new Error("Expected a smoke plan with states and a fixture file");
    const fixture = plan.fixtureFile;
    const done = (mark: string) =>
      poll(
        () => rpc<boolean>("host.smokeDone", { mark }),
        AbortSignal.timeout(90_000),
      );
    if ("nativeReady" in plan && plan.nativeReady === true)
      await done("native-window");
    const results = await runSmokeStates(
      plan.states,
      (step, signal) => perform(step, signal, services),
      async (mark, failures) => {
        await document.fonts.ready;
        // Let the webview present the state before the native capture reads its pixels.
        await new Promise<void>((ready) =>
          requestAnimationFrame(() => requestAnimationFrame(() => ready())),
        );
        const diagnostics = {
          ...snapshot(),
          ...(await facts(services, fixture)),
          ...(getSetting("appearance.femboyMode")
            ? { particles: backgroundFacts() }
            : {}),
          failures,
        };
        await rpc("host.smokeMark", { mark, diagnostics });
        await done(mark);
      },
    );
    await rpc("host.smokeComplete", { results, pageErrors: snapshot().errors });
  } catch (error) {
    console.error(error);
    await rpc("host.smokeFailure", { message: String(error) });
  }
}
