import assert from "node:assert/strict";
import { execFileSync, spawn } from "node:child_process";
import { once } from "node:events";
import { createWriteStream } from "node:fs";
import {
  mkdir,
  mkdtemp,
  readFile,
  writeFile,
  chmod,
  rm,
} from "node:fs/promises";
import { createServer } from "node:net";
import { join, resolve } from "node:path";
import { setTimeout as delay } from "node:timers/promises";
import webdriver from "selenium-webdriver";

const { By, Builder, Key, until } = webdriver;
const windows = process.platform === "win32";
const platform = windows ? "win" : "linux";
const output = resolve(process.env.VC_SMOKE_ARTIFACTS ?? "tmp/shots");
await mkdir(output, { recursive: true });
await mkdir("tmp", { recursive: true });
const profile = await mkdtemp(resolve("tmp", "ui-smoke-"));
const app = resolve(
  process.env.VISCOSITY_DESKTOP_BINARY ??
    `target/debug/viscosity-code-desktop${windows ? ".exe" : ""}`,
);
const fixture = join(profile, "workspace");
const manifest = join(profile, "guest.json");
const appLog = join(output, "app-stderr.log");
for (const leaf of ["workspace", "data", "local", "config", "cache", "home"]) {
  await mkdir(join(profile, leaf));
}
await writeFile(appLog, "");
const env = {
  ...process.env,
  APPDATA: join(profile, "data"),
  LOCALAPPDATA: join(profile, "local"),
  XDG_DATA_HOME: join(profile, "data"),
  XDG_CONFIG_HOME: join(profile, "config"),
  XDG_CACHE_HOME: join(profile, "cache"),
  XDG_RUNTIME_DIR: profile,
  VISCOSITY_SMOKE_DIAGNOSTICS: manifest,
  VISCOSITY_SMOKE_DATA_DIR: join(profile, "data"),
  WEBVIEW2_USER_DATA_FOLDER: join(profile, "local"),
  VISCOSITY_SMOKE_APP_LOG: appLog,
  ...(windows
    ? {}
    : { HOME: join(profile, "home"), SHELL: "/bin/sh", PS1: "smoke $ " }),
};
const git = (...args) =>
  execFileSync("git", ["-C", fixture, ...args], {
    stdio: "pipe",
    windowsHide: true,
  });
const source = join(fixture, "index.ts");
await writeFile(join(fixture, "README.md"), "# Desktop smoke workspace\n");
await writeFile(source, "export const smoke = 42;\n");
git("init", "-b", "main");
git("add", ".");
git(
  "-c",
  "user.name=Fixture",
  "-c",
  "user.email=fixture@example.test",
  "-c",
  "commit.gpgsign=false",
  "commit",
  "-m",
  "Initial",
);
await writeFile(source, "export const smoke = 43;\n");

const replay = await readFile(
  "fixtures/agent-streams/claude-multi.ndjson",
  "utf8",
);
const agent = join(profile, "fixture-agent.mjs");
await writeFile(
  agent,
  `#!/usr/bin/env node
import { setTimeout as delay } from "node:timers/promises";
if (process.argv.includes("--version")) console.log("2.1.332 (fixture)");
else if (process.argv.includes("auth")) console.log(JSON.stringify({ loggedIn: true, authMethod: "fixture" }));
else {
  for await (const chunk of process.stdin) { void chunk; }
  const lines = ${JSON.stringify(replay.trim().split("\n").slice(0, 11))};
  for (const line of lines) { console.log(line); await delay(30); }
}
`,
);
await chmod(agent, 0o755);
const shim = join(profile, "fixture-agent.cmd");
if (windows)
  await writeFile(
    shim,
    '@ECHO off\r\nSET dp0=%~dp0\r\nSET "_prog=node"\r\n"%_prog%" "%dp0%\\fixture-agent.mjs" %*\r\n',
  );

async function reserve() {
  const listener = createServer().listen(0, "127.0.0.1");
  await once(listener, "listening");
  const { port } = listener.address();
  await new Promise((done) => listener.close(done));
  return port;
}
const port = await reserve();
const nativePort = await reserve();
const endpoint = `http://127.0.0.1:${port}`;
const native = process.env.VC_EDGE_DRIVER;
const driverProc =
  windows && !native
    ? null
    : spawn(
        windows ? "tauri-driver.exe" : "tauri-driver",
        [
          "--port",
          String(port),
          "--native-port",
          String(nativePort),
          ...(native ? ["--native-driver", native] : []),
        ],
        { env, windowsHide: true, stdio: ["ignore", "pipe", "pipe"] },
      );
const driverLog = createWriteStream(join(output, `${platform}-driver.log`));
driverProc?.stdout.pipe(driverLog, { end: false });
driverProc?.stderr.pipe(driverLog, { end: false });
if (driverProc) driverProc.on("close", () => driverLog.end());
else driverLog.end();
let launchError;
driverProc?.on("error", (error) => {
  launchError = error;
});

let driver;
let stage = "WebDriver session";
const report = {
  platform,
  webview2Version: process.env.VC_WEBVIEW2_VERSION ?? null,
  stages: [],
  error: null,
};

async function poll(check, message, limit = 20_000) {
  const end = Date.now() + limit;
  while (Date.now() < end) {
    if (await check()) return;
    await delay(80);
  }
  throw new Error(`Timed out waiting for ${message}`);
}
async function readGuest() {
  try {
    return JSON.parse(await readFile(manifest, "utf8"));
  } catch (error) {
    if (error.code === "ENOENT" || error instanceof SyntaxError) return null;
    throw error;
  }
}
async function record(number, name) {
  await poll(readGuest, "native diagnostic PID");
  const data = await driver.executeScript("return window.__vcSmoke()");
  const nameOnDisk = `${platform}-${String(number).padStart(2, "0")}-${name}.png`;
  report.stages.push({ stage: name, ...data });
  await writeFile(
    join(output, nameOnDisk),
    Buffer.from(await driver.takeScreenshot(), "base64"),
  );
  console.log("PASS", name);
}
const css = By.css;
const xpath = By.xpath;
async function visible(locator, timeout = 20_000) {
  const element = await driver.wait(until.elementLocated(locator), timeout);
  await driver.wait(until.elementIsVisible(element), timeout);
  return element;
}
async function click(locator) {
  await (await visible(locator)).click();
}
const button = (name) =>
  xpath(`//button[normalize-space(.)="${name}" or @aria-label="${name}"]`);
const file = (name) =>
  xpath(`//*[@role="treeitem" and .//*[@title="${name}"]]`);
const tab = (name) =>
  xpath(`//*[@role="tab" and normalize-space(.)="${name}"]`);
const modifier = (key) =>
  driver
    .actions()
    .keyDown(Key.CONTROL)
    .sendKeys(key)
    .keyUp(Key.CONTROL)
    .perform();
async function text(locator, expected) {
  await poll(async () => {
    for (const element of await driver.findElements(locator)) {
      try {
        if ((await element.getText()).includes(expected)) return true;
      } catch (error) {
        if (error.name !== "StaleElementReferenceError") throw error;
      }
    }
    return false;
  }, JSON.stringify(expected));
}
async function setting(key, value) {
  return driver
    .executeAsyncScript(
      function (key, value, done) {
        window.__TAURI_INTERNALS__
          .invoke("rpc", {
            method: "settings.set",
            params: { scope: "user", key, value },
          })
          .then(
            () => done(null),
            (error) => done(error),
          );
      },
      key,
      value,
    )
    .then((error) => {
      assert.equal(error, null, JSON.stringify(error));
    });
}

async function fallback(error) {
  stage = "Windows first-launch fallback";
  report.webdriverBlocked = String(error);
  // Redirect actual stderr in the fallback because there is no driver.
  await rm(manifest, { force: true });
  await mkdir(join(profile, "fallback-data"), { recursive: true });
  await mkdir(join(profile, "fallback-webview"), { recursive: true });
  const child = spawn(app, [fixture], {
    env: {
      ...env,
      VISCOSITY_SMOKE_DATA_DIR: join(profile, "fallback-data"),
      WEBVIEW2_USER_DATA_FOLDER: join(profile, "fallback-webview"),
    },
    windowsHide: true,
    stdio: ["ignore", "ignore", "pipe"],
  });
  child.stderr.pipe(createWriteStream(join(output, "fallback-stderr.log")));
  try {
    await poll(
      async () => {
        const diagnostic = await readGuest();
        return diagnostic?.pid === child.pid && diagnostic.fonts?.greeting;
      },
      "first-launch diagnostics",
      90_000,
    );
    const script = resolve("e2e-desktop/windows-capture.ps1");
    const path = join(output, "win-01-greeting.png");
    execFileSync(
      "powershell.exe",
      ["-NoProfile", "-File", script, String(child.pid), path],
      { windowsHide: true, stdio: "inherit", timeout: 20_000 },
    );
    report.stages.push({
      stage: "greeting fallback",
      ...(await readGuest()),
    });
  } finally {
    if (child.exitCode === null && child.signalCode === null) {
      const exited = once(child, "exit");
      child.kill();
      await exited;
    }
  }
}

async function stopDriver() {
  if (
    !driverProc?.pid ||
    driverProc.exitCode !== null ||
    driverProc.signalCode !== null
  )
    return;
  const exited = once(driverProc, "exit");
  if (windows) {
    try {
      execFileSync(
        "taskkill.exe",
        ["/PID", String(driverProc.pid), "/T", "/F"],
        { windowsHide: true, stdio: "pipe", timeout: 10_000 },
      );
    } catch (error) {
      // A native driver may exit while its failure is being delivered.
      await new Promise((done) => setImmediate(done));
      if (driverProc.exitCode === null && driverProc.signalCode === null)
        throw error;
    }
  } else driverProc.kill();
  await exited;
}

async function connectDriver() {
  const controller = new AbortController();
  const timeout = windows ? 120_000 : 45_000;
  try {
    return await Promise.race([
      new Builder()
        .usingServer(endpoint)
        .withCapabilities({
          browserName: "wry",
          "tauri:options": { application: app, args: [fixture] },
        })
        .build(),
      delay(timeout, undefined, { signal: controller.signal }).then(() => {
        throw new Error(
          `WebDriver did not establish a session within ${timeout / 1000} seconds`,
        );
      }),
    ]);
  } finally {
    controller.abort();
  }
}

try {
  try {
    if (windows && !native)
      throw new Error(
        "No EdgeDriver matching the installed WebView2 build was available",
      );
    await poll(
      async () => {
        if (launchError) throw launchError;
        try {
          return (
            await fetch(endpoint + "/status", {
              signal: AbortSignal.timeout(1000),
            })
          ).ok;
        } catch {
          return false;
        }
      },
      "tauri-driver",
      windows ? 90_000 : 20_000,
    );
    driver = await connectDriver();
  } catch (error) {
    if (!windows) throw error;
    await stopDriver();
    await fallback(error);
    throw new Error(
      "Windows WebDriver unavailable. First-launch fallback captured.",
      { cause: error },
    );
  }

  stage = "greeting";
  await driver
    .manage()
    .window()
    .setRect({ x: 0, y: 0, width: 1280, height: 800 });
  await visible(css("h1"), windows ? 90_000 : 20_000);
  await visible(css('nav[aria-label="Views"]'));
  await text(css("h1"), "Good ");
  await record(1, "greeting");

  stage = "files";
  await click(button("Files"));
  await click(file("index.ts"));
  await text(css(".monaco-editor .view-lines"), "smoke = 43");
  await modifier(Key.END);
  await driver.actions().sendKeys(Key.ENTER, "// Saved by UI smoke").perform();
  await modifier("s");
  await poll(
    async () => (await readFile(source, "utf8")).includes("Saved by UI smoke"),
    "the edit on disk",
  );
  await record(2, "files");

  stage = "terminal";
  await modifier("`");
  await driver.wait(
    until.elementLocated(css(".xterm-helper-textarea")),
    20_000,
  );
  await poll(
    () =>
      driver.executeScript(
        "return document.activeElement?.classList.contains('xterm-helper-textarea')",
      ),
    "terminal focus",
  );
  const command = windows ? 'echo "win-$(40+2)"' : "echo win-$((40+2))";
  await driver.actions().sendKeys(command, Key.ENTER).perform();
  await text(css(".xterm-rows"), "win-42");
  await record(3, "terminal");
  await modifier("`");

  stage = "source control";
  await driver
    .actions()
    .keyDown(Key.CONTROL)
    .keyDown(Key.SHIFT)
    .sendKeys("g")
    .keyUp(Key.SHIFT)
    .keyUp(Key.CONTROL)
    .perform();
  await click(
    css(
      '[aria-label="Source Control view"] button[data-git-row][title="index.ts"]',
    ),
  );
  await visible(css(".monaco-diff-editor"));
  await text(
    css(".monaco-diff-editor .editor.original .view-lines"),
    "smoke = 42",
  );
  await text(
    css(".monaco-diff-editor .editor.modified .view-lines"),
    "Saved by UI smoke",
  );
  await record(4, "source-control");

  stage = "settings";
  await modifier(",");
  await click(button("Appearance"));
  await visible(tab("Settings"));
  await record(5, "appearance");

  stage = "femboy";
  const mode = xpath('//*[@role="switch" and contains(@aria-label,"Femboy")]');
  await click(mode);
  await poll(
    async () =>
      (await driver.executeScript(
        "return getComputedStyle(document.documentElement).getPropertyValue('--vc-accent').trim()",
      )) === "#ff4f9a",
    "Femboy accent",
  );
  await click(button("Close workbench"));
  await click(css('nav[aria-label="Views"] > button:first-of-type'));
  await visible(css('[aria-label="Chat"] h1'));
  await record(6, "femboy");
  await driver
    .actions()
    .keyDown(Key.CONTROL)
    .keyDown(Key.ALT)
    .sendKeys("b")
    .keyUp(Key.ALT)
    .keyUp(Key.CONTROL)
    .perform();
  await click(mode);

  stage = "ide";
  await setting("layout.mode", "ide");
  await setting("appearance.theme", "ink");
  await visible(css('nav[aria-label="Activity"]'));
  await poll(
    async () =>
      (await driver.executeScript(
        "return getComputedStyle(document.documentElement).getPropertyValue('--vc-accent').trim()",
      )) === "#e8e8ea",
    "Ink accent",
  );
  await record(7, "ide-ink");

  stage = "chat";
  await setting("agents.claude.executable", windows ? shim : agent);
  await setting("agents.defaultAdapter", "claude-code");
  await setting("agents.preferAcp", false);
  await setting("layout.mode", "chat");
  await visible(css('nav[aria-label="Views"]'));
  const agents = xpath('//summary[normalize-space(.)="Agents"]');
  await click(agents);
  await click(button("Refresh adapters"));
  const fixtureAdapter = css('section[aria-label="Claude Code (CLI)"]');
  await text(fixtureAdapter, "2.1.332 (fixture)");
  await text(fixtureAdapter, "Signed in");
  await click(agents);
  await click(button("New chat"));
  await click(button("Close workbench"));
  await poll(
    () =>
      driver.executeScript(() => {
        const textarea = document.querySelector(
          'textarea[placeholder="How can I help you today?"]',
        );
        if (!textarea || textarea.disabled || textarea.readOnly) return false;
        textarea.focus();
        return document.activeElement === textarea;
      }),
    "the chat composer",
  );
  await driver
    .actions()
    .sendKeys("Show the fixture tools", Key.ENTER)
    .perform();
  await text(css('[aria-label="Assistant message"]'), "I created");
  await text(css("details summary"), "Write");
  await record(8, "chat");
} catch (error) {
  report.error = { stage, message: error.stack ?? String(error) };
  console.error(report.error);
  if (driver) {
    const screenshot = await driver.takeScreenshot().catch(() => null);
    if (screenshot)
      await writeFile(
        join(output, `${platform}-failure.png`),
        Buffer.from(screenshot, "base64"),
      );
    report.lastPage = await driver
      .executeScript("return window.__vcSmoke?.()")
      .catch(() => null);
  }
  process.exitCode = 1;
} finally {
  await writeFile(
    join(output, `${platform}-diagnostics.json`),
    JSON.stringify(report, null, 2),
  );
  await driver?.quit().catch((error) => {
    console.error(error);
    process.exitCode = 1;
  });
  await stopDriver().catch((error) => {
    console.error(error);
    process.exitCode = 1;
  });
  await rm(profile, {
    recursive: true,
    force: true,
    maxRetries: 5,
    retryDelay: 100,
  });
}
