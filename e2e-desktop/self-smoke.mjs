import assert from "node:assert/strict";
import { execFileSync, spawn } from "node:child_process";
import { once } from "node:events";
import { createWriteStream } from "node:fs";
import { readFile, writeFile, rm } from "node:fs/promises";
import { join, resolve } from "node:path";
import { setTimeout as delay } from "node:timers/promises";
import { createFixture } from "./smoke-fixture.mjs";

const windows = process.platform === "win32";
const os = windows ? "win" : "linux";
const output = resolve(process.env.VC_SMOKE_ARTIFACTS ?? "tmp/shots");
const { profile, app, fixture, env, source, executable } =
  await createFixture(output);
const planPath = join(profile, "plan.json");
const mark = (number, name) =>
  `${os}-${String(number).padStart(2, "0")}-${name}`;
const marks = [
  mark(1, "greeting"),
  mark(2, "files"),
  mark(3, "terminal"),
  mark(4, "source-control"),
  mark(5, "appearance"),
  mark(6, "femboy"),
  mark(7, "ide-ink"),
  mark(8, "chat"),
];
const plan = [
  { waitForSelector: 'nav[aria-label="Views"]' },
  { waitForText: "Good ", selector: "h1", timeoutMs: 90_000 },
  { mark: marks[0] },
  { command: "view.showExplorer" },
  { openFile: "index.ts" },
  { waitForText: "smoke = 43", selector: ".monaco-editor .view-lines" },
  { typeInEditor: "\n// Saved by self-driven smoke\n" },
  { command: "file.save" },
  { mark: marks[1] },
  { command: "terminal.toggle" },
  { typeInTerminal: windows ? 'echo "win-$(40+2)"\r' : "echo win-$((40+2))\r" },
  { waitForText: "win-42", selector: ".xterm-rows" },
  { mark: marks[2] },
  { command: "terminal.toggle" },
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
    waitForText: "Saved by self-driven smoke",
    selector: ".monaco-diff-editor .editor.modified .view-lines",
  },
  { mark: marks[3] },
  { command: "settings.open" },
  { waitForSelector: 'nav[aria-label="Settings categories"]' },
  { mark: marks[4] },
  { setSetting: ["appearance.femboyMode", true] },
  { command: "view.toggleWorkbench" },
  { waitForSelector: '[aria-label="Chat"] h1' },
  { mark: marks[5] },
  { setSetting: ["appearance.femboyMode", false] },
  { command: "view.switchLayout" },
  { setSetting: ["appearance.theme", "ink"] },
  { waitForSelector: 'nav[aria-label="Activity"]' },
  { mark: marks[6] },
  { setSetting: ["agents.claude.executable", executable] },
  { setSetting: ["agents.defaultAdapter", "claude-code"] },
  { setSetting: ["agents.preferAcp", false] },
  { command: "view.switchLayout" },
  { command: "view.showAgents" },
  { click: '[aria-label="Agents view"] details summary' },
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
  { typeInChat: "Show the fixture tools\r" },
  { waitForText: "I created", selector: '[aria-label="Assistant message"]' },
  { waitForText: "Write", selector: "details summary" },
  { mark: marks[7] },
];
await writeFile(planPath, JSON.stringify(plan));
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
  webview2Version: process.env.VC_WEBVIEW2_VERSION ?? null,
  stages,
  error: null,
};
async function optionalJson(path) {
  try {
    return JSON.parse(await readFile(path, "utf8"));
  } catch (error) {
    if (error.code === "ENOENT") return null;
    throw error;
  }
}
async function ready(name, timeout) {
  const expires = Date.now() + timeout;
  while (Date.now() < expires) {
    if (spawnError) throw spawnError;
    const failure = await optionalJson(join(profile, "plan-error.json"));
    if (failure) throw new Error(failure.message);
    const snapshot = await optionalJson(join(profile, `${name}.ready`));
    if (snapshot) return snapshot;
    if (child.exitCode !== null || child.signalCode !== null)
      throw new Error(
        `App exited before ${name}: ${child.exitCode ?? child.signalCode}`,
      );
    await delay(70);
  }
  throw new Error(`Timed out waiting for ${name}.ready`);
}
try {
  for (const [index, name] of marks.entries()) {
    const snapshot = await ready(name, index === 0 ? 120_000 : 85_000);
    assert.equal(snapshot.pid, child.pid);
    if (windows && snapshot.webviewVersion)
      report.webview2Version = snapshot.webviewVersion;
    if (index === 1) {
      assert(snapshot.editorFontPx > 0, "Monaco's computed font size was zero");
      assert.match(
        await readFile(source, "utf8"),
        /Saved by self-driven smoke/,
      );
    }
    if (index === 2)
      assert(snapshot.terminalRowHeight > 0, "xterm row height was zero");
    if (index === 5) assert.equal(snapshot.accent, "#ff4f9a");
    if (index === 6) {
      assert.equal(snapshot.layout, "ide");
      assert.equal(snapshot.accent, "#e8e8ea");
    }
    const file = join(output, `${name}.png`);
    if (windows) {
      execFileSync(
        "powershell.exe",
        [
          "-NoProfile",
          "-File",
          resolve("e2e-desktop/windows-capture.ps1"),
          String(child.pid),
          file,
        ],
        { windowsHide: true, stdio: "inherit", timeout: 15_000 },
      );
    } else {
      execFileSync("bash", ["e2e-desktop/linux-capture.sh", file], {
        stdio: "inherit",
        timeout: 15_000,
      });
    }
    const png = await readFile(file);
    assert.equal(png.subarray(1, 4).toString(), "PNG");
    stages.push({
      mark: name,
      captureSize: [png.readUInt32BE(16), png.readUInt32BE(20)],
      ...snapshot,
    });
    await writeFile(join(profile, `${name}.done`), "");
    console.log("PASS", name);
  }
} catch (error) {
  report.error = String(error);
  console.error(error);
  process.exitCode = 1;
} finally {
  await writeFile(
    join(output, `${os}-diagnostics.json`),
    JSON.stringify(report, null, 2),
  );
  if (child.pid && child.exitCode === null && child.signalCode === null) {
    const exited = once(child, "exit");
    child.kill();
    await exited;
  }
  await rm(profile, {
    recursive: true,
    force: true,
    maxRetries: 5,
    retryDelay: 100,
  });
}
