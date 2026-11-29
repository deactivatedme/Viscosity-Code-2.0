import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { once } from "node:events";
import { createWriteStream } from "node:fs";
import {
  mkdir,
  readFile,
  readdir,
  readlink,
  realpath,
  rm,
  writeFile,
} from "node:fs/promises";
import { createServer } from "node:net";
import { join, resolve } from "node:path";
import { DatabaseSync } from "node:sqlite";
import { setTimeout as wait } from "node:timers/promises";
import webdriver from "selenium-webdriver";
import { startWindowManager } from "./window-manager.mjs";

const { By, Builder, Key, until } = webdriver;
const timeout = 15_000;
const fixture = join(process.argv[2], "workspace");
const file = join(fixture, "README.md");
const screenshotPrefix = process.env.VISCOSITY_DESKTOP_BINARY
  ? "release"
  : "m4a";
const marker = "unique line from desktop acceptance";
const app = resolve(
  process.env.VISCOSITY_DESKTOP_BINARY ?? "target/debug/viscosity-code-desktop",
);
const dbPath = join(
  process.env.XDG_DATA_HOME,
  "com.viscosity.code",
  "state.db",
);
let stage = "initialize";
let driver;
const windowManager = await startWindowManager();

async function reserve() {
  const server = createServer().listen(0, "127.0.0.1");
  await once(server, "listening");
  return server;
}
const ports = await Promise.all([reserve(), reserve()]);
const [port, nativePort] = ports.map((server) => server.address().port);
await Promise.all(
  ports.map(
    (server) =>
      new Promise((done, reject) =>
        server.close((error) => (error ? reject(error) : done())),
      ),
  ),
);
const endpoint = `http://127.0.0.1:${port}`;
const driverProcess = spawn(
  "tauri-driver",
  ["--port", String(port), "--native-port", String(nativePort)],
  {
    stdio: ["ignore", "pipe", "pipe"],
  },
);
const driverLog = createWriteStream("tmp/m4a-tauri-driver.log");
driverProcess.stdout.pipe(driverLog);
driverProcess.stderr.pipe(driverLog);
let driverFailure;
driverProcess.on("error", (error) => {
  driverFailure = error;
});

async function poll(action, description) {
  const end = Date.now() + timeout;
  let last;
  while (Date.now() < end) {
    try {
      if (await action()) return;
    } catch (error) {
      last = error;
    }
    await wait(75);
  }
  throw new Error(
    `Timed out waiting for ${description}${last ? `: ${last.message}` : ""}`,
  );
}

async function launch(args) {
  return new Builder()
    .usingServer(endpoint)
    .withCapabilities({
      browserName: "wry",
      "tauri:options": { application: app, args },
    })
    .build();
}
const source = By.css(".monaco-editor .view-lines");
const terminal = By.css(".xterm-rows");
const filesNav = By.xpath(
  '//nav[@aria-label="Views"]//button[normalize-space(.)="Files"]',
);
const readme = By.xpath('//*[@role="treeitem" and .//*[@title="README.md"]]');
const tab = By.xpath(
  '//button[@role="tab" and normalize-space(.)="README.md"]',
);

async function textContains(selector, text) {
  await driver.wait(
    async () => {
      for (const element of await driver.findElements(selector)) {
        if ((await element.getText()).replaceAll("\u00a0", " ").includes(text))
          return true;
      }
      return false;
    },
    timeout,
    `Expected text ${text}`,
  );
}

async function screenshot(name) {
  await writeFile(
    `tmp/shots/${name}.png`,
    Buffer.from(await driver.takeScreenshot(), "base64"),
  );
}
const press = (key) =>
  driver
    .actions()
    .keyDown(Key.CONTROL)
    .sendKeys(key)
    .keyUp(Key.CONTROL)
    .perform();

async function appProcesses() {
  const absoluteApp = await realpath(app);
  const snapshot = new Map();
  await Promise.all(
    (await readdir("/proc"))
      .filter((entry) => /^\d+$/.test(entry))
      .map(async (entry) => {
        try {
          const status = await readFile(`/proc/${entry}/status`, "utf8");
          const parent = Number(status.match(/^PPid:\s+(\d+)/m)?.[1]);
          const rss = Number(status.match(/^VmRSS:\s+(\d+)/m)?.[1] ?? 0);
          const exe = await readlink(`/proc/${entry}/exe`).catch(() => "");
          snapshot.set(Number(entry), { parent, rss, exe });
        } catch (error) {
          if (!["ENOENT", "EACCES", "ESRCH"].includes(error.code)) throw error;
        }
      }),
  );
  const roots = new Set(
    [...snapshot]
      .filter(([, { exe }]) => exe === absoluteApp)
      .map(([pid]) => pid),
  );
  const members = new Set(roots);
  let previous;
  do {
    previous = members.size;
    for (const [pid, { parent }] of snapshot)
      if (members.has(parent)) members.add(pid);
  } while (previous !== members.size);
  return {
    roots: roots.size,
    processes: members.size,
    rssKiB: [...members].reduce((sum, pid) => sum + snapshot.get(pid).rss, 0),
  };
}

async function measureRelease() {
  const starts = [];
  const welcomeHeading = By.xpath(
    '//h1[starts-with(normalize-space(.),"Good ")]',
  );
  for (let run = 0; run < 5; run++) {
    const started = Date.now();
    driver = await launch([]);
    const heading = await driver.wait(
      until.elementLocated(welcomeHeading),
      timeout,
    );
    await driver.wait(until.elementIsVisible(heading), timeout);
    const visible = Date.now();
    const hello = await driver.executeScript(
      "const mark = performance.getEntriesByName('viscosity.host.hello')[0]; return mark && performance.timeOrigin + mark.startTime",
    );
    assert.equal(typeof hello, "number");
    starts.push({
      helloMs: Math.round(hello - started),
      welcomeMs: visible - started,
    });
    if (run === 0) {
      await wait(Math.max(0, started + 10_000 - Date.now()));
      const welcome = await appProcesses();
      assert(welcome.roots === 1 && welcome.rssKiB > 0);
      console.log("PERFORMANCE welcome", JSON.stringify(welcome));
    }
    await driver.quit();
    driver = undefined;
    await poll(
      async () => (await appProcesses()).roots === 0,
      "release process exit",
    );
    for (const directory of [
      process.env.XDG_DATA_HOME,
      process.env.XDG_CONFIG_HOME,
      process.env.XDG_CACHE_HOME,
    ])
      await rm(join(directory, "com.viscosity.code"), {
        recursive: true,
        force: true,
      });
  }
  console.log("PERFORMANCE starts", JSON.stringify(starts));
  driver = await launch([fixture]);
  await (await driver.wait(until.elementLocated(filesNav), timeout)).click();
  const item = await driver.wait(until.elementLocated(readme), timeout);
  await item.click();
  await textContains(source, "Desktop fixture");
  await wait(10_000);
  const editor = await appProcesses();
  assert(editor.roots === 1 && editor.rssKiB > 0);
  console.log("PERFORMANCE editor", JSON.stringify(editor));
}

try {
  await mkdir(fixture, { recursive: true });
  await writeFile(file, "# Desktop fixture\n");
  await poll(async () => {
    if (driverFailure) throw driverFailure;
    return (
      await fetch(endpoint + "/status", { signal: AbortSignal.timeout(1000) })
    ).ok;
  }, "tauri-driver");

  if (process.env.VISCOSITY_DESKTOP_PERFORMANCE === "1") {
    stage = "measure extracted release binary";
    await measureRelease();
  } else {
    stage = "launch with the fixture folder";
    driver = await launch([fixture]);
    await (await driver.wait(until.elementLocated(filesNav), timeout)).click();
    const item = await driver.wait(until.elementLocated(readme), timeout);
    await driver.wait(until.elementIsVisible(item), timeout);
    await item.click();
    await textContains(source, "Desktop fixture");
    console.log("PASS launch argument opened the fixture and README.md");

    stage = "edit README.md and save with Ctrl+S";
    await press(Key.END);
    await driver.actions().sendKeys(marker).perform();
    await textContains(source, marker);
    await press("s");
    await poll(
      async () => (await readFile(file, "utf8")).includes(marker),
      "the edited line on disk",
    );
    await screenshot(`${screenshotPrefix}-desktop-editor`);
    console.log("PASS WebKit typed and saved the unique line");

    stage = "open a terminal and run the acceptance command";
    await press("`");
    const input = await driver.wait(
      until.elementLocated(By.css(".xterm-helper-textarea")),
      timeout,
    );
    await driver.wait(
      async () =>
        driver.executeScript(
          "return document.activeElement?.classList.contains('xterm-helper-textarea')",
        ),
      timeout,
    );
    assert(await input.getAttribute("class"));
    await driver.actions().sendKeys("echo desk-$((40+2))", Key.ENTER).perform();
    await textContains(terminal, "desk-42");
    console.log("PASS terminal printed desk-42");

    stage = "quit and restore without the launch argument";
    await poll(() => {
      const db = new DatabaseSync(dbPath, { readOnly: true });
      try {
        const row = db
          .prepare("SELECT state_json FROM workspaces WHERE root_path = ?")
          .get(fixture);
        const active = JSON.parse(row?.state_json ?? "{}").editor?.groups
          ?.groups?.[0]?.activePath;
        return active === file;
      } finally {
        db.close();
      }
    }, "the saved active editor state");
    await driver.quit();
    driver = undefined;
    driver = await launch([]);
    await (await driver.wait(until.elementLocated(filesNav), timeout)).click();
    await driver.wait(until.elementLocated(readme), timeout);
    await driver.wait(until.elementLocated(tab), timeout);
    await textContains(source, marker);
    await driver.wait(
      async () =>
        (
          await driver.findElements(
            By.css('[aria-label="Terminal panel"]:not([hidden])'),
          )
        ).length === 0,
      timeout,
    );
    await poll(() => {
      const db = new DatabaseSync(dbPath, { readOnly: true });
      try {
        return (
          db
            .prepare(
              "SELECT value_json FROM settings WHERE scope = 'user' AND key = 'layout.panelVisible'",
            )
            .get()?.value_json === "false"
        );
      } finally {
        db.close();
      }
    }, "the empty terminal panel to be hidden in saved settings");
    await screenshot(`${screenshotPrefix}-desktop-restored`);
    console.log(
      "PASS relaunch restored the workspace, README tab, and saved line with no empty terminal panel",
    );

    stage = "maximize and restore through the custom title bar";
    const bar = await driver.wait(
      until.elementLocated(By.css("[data-titlebar]")),
      timeout,
    );
    const controls = await bar.findElements(
      By.css('[role="group"][aria-label="Window"] button'),
    );
    assert.deepEqual(
      await Promise.all(
        controls.map((item) => item.getAttribute("aria-label")),
      ),
      ["Minimize", "Maximize", "Close"],
    );
    if (!windowManager) {
      console.log(
        "SKIP maximize/restore: no window manager is installed for this Xvfb display",
      );
    } else {
      const size = async () => {
        const [width, height] = await driver.executeScript(
          "return [innerWidth, innerHeight]",
        );
        return width * height;
      };
      const restored = await size();
      await bar.findElement(By.css('button[aria-label="Maximize"]')).click();
      await poll(async () => (await size()) > restored, "a larger window");
      await driver.wait(
        until.elementLocated(
          By.css('[data-titlebar] button[aria-label="Restore"]'),
        ),
        timeout,
      );
      assert.equal(
        await driver.executeScript(
          "return document.documentElement.dataset.windowMaximized",
        ),
        "true",
      );
      await screenshot(`${screenshotPrefix}-desktop-maximized`);
      await driver
        .findElement(By.css('[data-titlebar] button[aria-label="Restore"]'))
        .click();
      await poll(
        async () => (await size()) === restored,
        "the restored window size",
      );
      await driver.wait(
        until.elementLocated(
          By.css('[data-titlebar] button[aria-label="Maximize"]'),
        ),
        timeout,
      );
      console.log(
        `PASS title bar Maximize grew the window and Restore returned it (${windowManager.name})`,
      );
    }

    stage = "close through the custom title bar";
    // The window closes while WebDriver waits for the click reply.
    await driver
      .findElement(By.css('[data-titlebar] button[aria-label="Close"]'))
      .click()
      .catch((error) => {
        if (
          !/Session terminated|no such window|disconnected/i.test(error.message)
        )
          throw error;
      });
    await poll(
      async () => (await appProcesses()).roots === 0,
      "the app to exit after Close",
    );
    await driver.quit().catch(() => {});
    driver = undefined;
    console.log("PASS title bar Close exited the app");
  }
} catch (error) {
  console.error(`FAIL desktop step: ${stage}`, error);
  if (driver)
    await screenshot(`${screenshotPrefix}-desktop-failure`).catch(() => {});
  process.exitCode = 1;
} finally {
  if (driver)
    await driver.quit().catch((error) => {
      console.error(error);
      process.exitCode = 1;
    });
  windowManager?.stop();
  if (
    driverProcess.exitCode === null &&
    driverProcess.signalCode === null &&
    driverProcess.pid
  ) {
    const exited = once(driverProcess, "exit");
    driverProcess.kill("SIGTERM");
    await exited;
  }
}
