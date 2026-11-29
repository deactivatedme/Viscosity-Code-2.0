import assert from "node:assert/strict";
import { execFileSync, spawn } from "node:child_process";
import { once } from "node:events";
import { createWriteStream } from "node:fs";
import { readFile, writeFile, rm } from "node:fs/promises";
import { join, resolve } from "node:path";
import { setTimeout as delay } from "node:timers/promises";
import { createFixture } from "./smoke-fixture.mjs";
import { startWindowManager } from "./window-manager.mjs";

const windows = process.platform === "win32";
const os = windows ? "win" : "linux";
const output = resolve(process.env.VC_SMOKE_ARTIFACTS ?? "tmp/shots");
const { profile, app, fixture, env, source, executable } =
  await createFixture(output);
const planPath = join(profile, "plan.json");
const windowManager = windows ? null : await startWindowManager();
// Windows maximizes natively; Linux needs a window manager on the Xvfb display.
const canMaximize = windows || !!windowManager;
const mark = (number, name) =>
  `${os}-${String(number).padStart(2, "0")}-${name}`;
const states = [
  {
    name: mark(1, "greeting"),
    before: [
      { waitForSelector: 'nav[aria-label="Views"]' },
      { waitForSelector: "[data-titlebar]" },
      { waitForText: "Good ", selector: "h1", timeoutMs: 90_000 },
    ],
  },
  {
    name: mark(2, "files"),
    before: [
      { command: "view.showExplorer" },
      { openFile: "index.ts" },
      { waitForText: "smoke = 43", selector: ".monaco-editor .view-lines" },
    ],
    after:
      process.env.VC_SMOKE_INJECT_FAILURE === "1"
        ? [
            {
              waitForText: "Smoke injection: this element is absent",
              timeoutMs: 100,
            },
          ]
        : [
            { typeInEditor: "\n// Saved by self-driven smoke\n" },
            { command: "file.save" },
          ],
  },
  {
    name: mark(3, "terminal"),
    before: [
      { command: "terminal.toggle" },
      { waitForSelector: ".xterm-rows > div" },
    ],
    after: [
      {
        typeInTerminal: windows
          ? 'echo "win-$(40+2)"\r'
          : "echo win-$((40+2))\r",
      },
      { waitForText: "win-42", selector: ".xterm-rows" },
    ],
  },
  {
    name: mark(4, "source-control"),
    before: [
      {
        clickIfVisible:
          '[aria-label="Terminal panel"] button[aria-label="Close Panel"]',
      },
      { command: "view.showSourceControl" },
      {
        click:
          '[aria-label="Source Control view"] button[data-git-row][title="index.ts"]',
      },
      {
        waitForText: "smoke = 42",
        selector: ".monaco-diff-editor .editor.original .view-lines",
      },
      {
        waitForText: "smoke = 43",
        selector: ".monaco-diff-editor .editor.modified .view-lines",
      },
    ],
  },
  {
    name: mark(5, "appearance"),
    before: [
      { command: "settings.open" },
      { waitForSelector: 'nav[aria-label="Settings categories"]' },
    ],
  },
  {
    name: mark(6, "femboy"),
    before: [
      { command: "view.showAgents" },
      { setSetting: ["appearance.femboyMode", true] },
      { clickIfVisible: 'button[aria-label="Close workbench"]' },
      { waitForSelector: '[aria-label="Chat"] h1' },
      { delayMs: 1500 },
    ],
  },
  {
    name: mark(7, "ide-ink"),
    before: [
      { setSetting: ["appearance.femboyMode", false] },
      { setSetting: ["layout.mode", "ide"] },
      { setSetting: ["appearance.theme", "ink"] },
      { waitForSelector: 'nav[aria-label="Activity"]' },
      // Let colour transitions from the theme switch settle before capture.
      { delayMs: 500 },
    ],
  },
  {
    name: mark(8, "chat"),
    before: [
      { setSetting: ["agents.claude.executable", executable] },
      { setSetting: ["agents.defaultAdapter", "claude-code"] },
      { setSetting: ["agents.showCliIntegrations", true] },
      { setSetting: ["layout.mode", "chat"] },
      { command: "view.showAgents" },
      {
        clickIfVisible:
          '[aria-label="Agents view"] details:not([open]) summary',
      },
      { command: "agents.refresh" },
      {
        waitForText: "2.1.332 (fixture)",
        selector: 'section[aria-label="Claude Code (CLI)"]',
      },
      {
        waitForText: "Signed in",
        selector: 'section[aria-label="Claude Code (CLI)"]',
      },
      { command: "agents.newChat" },
      { clickIfVisible: 'button[aria-label="Close workbench"]' },
      { waitForSelector: 'textarea[placeholder="How can I help you today?"]' },
    ],
    after: [
      { typeInChat: "Show the fixture tools\r" },
      {
        waitForText: "I created",
        selector: '[aria-label="Assistant message"]',
      },
      { waitForText: "Write", selector: "details summary" },
    ],
  },
  {
    name: mark(9, "maximized"),
    before: [
      { click: '[data-titlebar] button[aria-label="Maximize"]' },
      ...(canMaximize
        ? [
            {
              waitForSelector: '[data-titlebar] button[aria-label="Restore"]',
            },
          ]
        : []),
      { delayMs: 600 },
    ],
    after: canMaximize
      ? [
          { click: '[data-titlebar] button[aria-label="Restore"]' },
          { waitForSelector: '[data-titlebar] button[aria-label="Maximize"]' },
          { delayMs: 600 },
        ]
      : undefined,
  },
];
const marks = states.flatMap(({ name, after }) =>
  after ? [name, `${name}-after`] : [name],
);
await writeFile(
  planPath,
  JSON.stringify({ states, fixtureFile: "index.ts", nativeReady: windows }),
);
const child = spawn(app, [fixture], {
  env: {
    ...env,
    VISCOSITY_UI_SMOKE: planPath,
    WEBVIEW2_USER_DATA_FOLDER: join(profile, "local"),
  },
  windowsHide: true,
  stdio: ["ignore", "ignore", "pipe"],
});
const stderr = createWriteStream(join(output, `${os}-launcher-stderr.log`));
child.stderr.pipe(stderr);
let spawnError;
child.on("error", (error) => {
  spawnError = error;
});
const stages = [];
const report = {
  platform: os,
  windowManager: windows ? "native" : (windowManager?.name ?? null),
  webview2Version: process.env.VC_WEBVIEW2_VERSION ?? null,
  stages,
  nativeWindow: null,
  errors: [],
};
async function optionalJson(path) {
  try {
    return JSON.parse(await readFile(path, "utf8"));
  } catch (error) {
    if (error.code === "ENOENT") return null;
    throw error;
  }
}
async function awaitFile(file, timeout) {
  const expires = Date.now() + timeout;
  while (Date.now() < expires) {
    if (spawnError) throw spawnError;
    const failure = await optionalJson(join(profile, "plan-error.json"));
    if (failure) throw new Error(failure.message);
    const snapshot = await optionalJson(join(profile, file));
    if (snapshot) return snapshot;
    if (child.exitCode !== null || child.signalCode !== null)
      throw new Error(
        `App exited before ${file}: ${child.exitCode ?? child.signalCode}`,
      );
    await delay(70);
  }
  throw new Error(`Timed out waiting for ${file}`);
}
function recordError(step, error, target = report.errors) {
  target.push({ step, error: String(error) });
  console.error(`FAIL ${step}: ${String(error)}`);
}

const seenPageErrors = new Set();
function recordPageErrors(mark, errors) {
  for (const error of errors) {
    const key = JSON.stringify(error);
    if (seenPageErrors.has(key)) continue;
    seenPageErrors.add(key);
    recordError(
      mark,
      `Uncaught page error: ${error.message ?? error.resource}`,
    );
  }
}

function windowsCapture(file, options = [], timeout = 20_000) {
  execFileSync(
    "powershell.exe",
    [
      "-NoProfile",
      "-File",
      resolve("e2e-desktop/windows-capture.ps1"),
      String(child.pid),
      file,
      ...options,
    ],
    { windowsHide: true, stdio: "inherit", timeout },
  );
}

try {
  if (windows) {
    try {
      const file = join(output, "win-native-window.json");
      windowsCapture(file, ["-DiagnosticsOnly"], 70_000);
      report.nativeWindow = await optionalJson(file);
      assert(
        report.nativeWindow?.fullyInside,
        "Native window exceeds monitor work area",
      );
    } catch (error) {
      recordError("native-window", error);
    } finally {
      await writeFile(join(profile, "native-window.done"), "");
    }
  }
  for (const name of marks) {
    const snapshot = await awaitFile(`${name}.ready`, 280_000);
    const stage = { mark: name, ...snapshot };
    stages.push(stage);
    recordPageErrors(name, snapshot.errors);
    try {
      const file = join(output, `${name}.png`);
      if (windows) {
        windowsCapture(file);
      } else {
        execFileSync("bash", ["e2e-desktop/linux-capture.sh", file], {
          stdio: "inherit",
          timeout: 15_000,
        });
      }
      const png = await readFile(file);
      assert.equal(png.subarray(1, 4).toString(), "PNG");
      stage.captureSize = [png.readUInt32BE(16), png.readUInt32BE(20)];
      assert.equal(snapshot.pid, child.pid);
      if (windows && snapshot.webviewVersion)
        report.webview2Version = snapshot.webviewVersion;
      if (!snapshot.failures.length) {
        if (name === mark(2, "files")) {
          assert(
            snapshot.editor.fontPx > 0,
            "Monaco's computed font size was zero",
          );
          assert.equal(snapshot.editor.loadState, "ready");
          assert.equal(snapshot.editor.readOnly, false);
          assert(snapshot.files.explorerRows > 0, "No explorer rows");
          assert(snapshot.files.fixtureRead?.ok, "Fixture fs.readFile failed");
        }
        if (name === `${mark(2, "files")}-after`)
          assert.match(
            await readFile(source, "utf8"),
            /Saved by self-driven smoke/,
          );
        if (name.startsWith(mark(3, "terminal"))) {
          assert(snapshot.terminal.program, "No terminal program");
          assert(snapshot.terminal.rowHeight > 0, "xterm row height was zero");
        }
        if (name === mark(4, "source-control"))
          assert.equal(snapshot.sourceControl.detected, true);
        if (name === mark(6, "femboy"))
          assert.equal(snapshot.accent, "#ff4f9a");
        if (name === mark(1, "greeting")) {
          assert(snapshot.window?.titleBar, "No custom title bar");
          assert.deepEqual(snapshot.window.controls, [
            "Minimize",
            "Maximize",
            "Close",
          ]);
        }
        if (name === mark(9, "maximized") && canMaximize) {
          assert.equal(snapshot.window.maximized, "true");
          assert.equal(snapshot.window.frame, "false");
          const before = stages.find(
            (item) => item.mark === mark(8, "chat"),
          )?.innerSize;
          assert(
            before &&
              snapshot.innerSize[0] * snapshot.innerSize[1] >
                before[0] * before[1],
            "Maximize did not enlarge the window",
          );
        }
        if (name === `${mark(9, "maximized")}-after`)
          assert.equal(snapshot.window.maximized, "false");
        if (name === mark(7, "ide-ink")) {
          assert.equal(snapshot.layout, "ide");
          assert.equal(snapshot.accent, "#e8e8ea");
        }
      }
      console.log(
        snapshot.failures.length || snapshot.errors.length
          ? "CAPTURED FAILED STATE"
          : "PASS",
        name,
      );
    } catch (error) {
      recordError(name, error);
    } finally {
      await writeFile(join(profile, `${name}.done`), "");
    }
  }
  const { results, pageErrors } = await awaitFile("plan-result.json", 20_000);
  recordPageErrors("completion", pageErrors);
  report.results = results;
  for (const { name, failures } of results)
    for (const { step, error } of failures)
      recordError(`${name}/${step}`, error);
} catch (error) {
  recordError("plan", error);
} finally {
  if (report.errors.length) process.exitCode = 1;
  await writeFile(
    join(output, `${os}-diagnostics.json`),
    JSON.stringify(report, null, 2),
  );
  if (child.pid && child.exitCode === null && child.signalCode === null) {
    const exited = once(child, "exit");
    child.kill();
    await exited;
  }
  windowManager?.stop();
  await rm(profile, {
    recursive: true,
    force: true,
    maxRetries: 5,
    retryDelay: 100,
  });
}
