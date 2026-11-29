// Secondary WebDriver check. The self-driven smoke captures the full scenario.
import assert from "node:assert/strict";
import { execFile, execFileSync, spawn } from "node:child_process";
import { once } from "node:events";
import { closeSync, openSync } from "node:fs";
import { access, mkdir, readFile, rm, writeFile } from "node:fs/promises";
import { createServer } from "node:net";
import { dirname, join, resolve } from "node:path";
import { setTimeout as delay } from "node:timers/promises";
import { promisify } from "node:util";
import webdriver from "selenium-webdriver";
import { createFixture } from "./smoke-fixture.mjs";

const exec = promisify(execFile);
const output = resolve(process.env.VC_SMOKE_ARTIFACTS ?? "tmp/shots");
const { profile, app, fixture, manifest, env } = await createFixture(
  output,
  "webdriver-app-stderr.log",
);
const native = process.env.VC_EDGE_DRIVER;
const runtime = process.env.VC_WEBVIEW2_VERSION;
const report = {
  application: app,
  applicationExists: false,
  runtime,
  driverVersion: null,
  attempts: [],
  strategy: null,
  error: null,
};
const driverLog = join(output, "win-driver.log");
await writeFile(driverLog, "");

async function reservePorts() {
  const listeners = [
    createServer().listen(0, "127.0.0.1"),
    createServer().listen(0, "127.0.0.1"),
  ];
  await Promise.all(listeners.map((listener) => once(listener, "listening")));
  const ports = listeners.map((listener) => listener.address().port);
  await Promise.all(
    listeners.map((listener) => new Promise((done) => listener.close(done))),
  );
  return ports;
}

async function collectProcesses() {
  try {
    const { stdout } = await exec(
      "powershell.exe",
      [
        "-NoProfile",
        "-Command",
        "Get-CimInstance Win32_Process -Filter \"Name = 'msedgewebview2.exe'\" | Select-Object ProcessId,ParentProcessId,CommandLine | ConvertTo-Json -Compress",
      ],
      { windowsHide: true, timeout: 10_000 },
    );
    const data = stdout.trim() ? JSON.parse(stdout) : [];
    return Array.isArray(data) ? data : [data];
  } catch (error) {
    return [{ error: String(error) }];
  }
}

async function inspectPorts(processes, userData, hostEnv) {
  const dirs = new Set(
    [
      userData,
      join(dirname(app), `${app.split(/[/\\]/).at(-1)}.WebView2`),
      hostEnv.LOCALAPPDATA && join(hostEnv.LOCALAPPDATA, "com.viscosity.code"),
    ].filter(Boolean),
  );
  for (const item of processes) {
    const candidate = /--user-data-dir(?:=|\s+)(?:"([^"]+)"|([^\s"]+))/.exec(
      item.CommandLine ?? "",
    );
    if (candidate) dirs.add(candidate[1] ?? candidate[2]);
  }
  return Promise.all(
    [...dirs]
      .flatMap((dir) => [
        join(dir, "DevToolsActivePort"),
        join(dir, "EBWebView", "DevToolsActivePort"),
      ])
      .map(async (path) => ({
        path,
        exists: await access(path).then(
          () => true,
          () => false,
        ),
      })),
  );
}

async function attempt(strategy) {
  const [port, nativePort] = await reservePorts();
  const endpoint = `http://127.0.0.1:${port}`;
  const userData =
    strategy === "explicit" ? join(profile, "explicit-webview") : undefined;
  if (userData) await mkdir(userData);
  const attemptEnv = {
    ...env,
    VC_EDGE_LOG: join(output, `win-edge-${strategy}.log`),
    VISCOSITY_DATA_DIR: join(profile, `host-${strategy}`),
  };
  delete attemptEnv.WEBVIEW2_USER_DATA_FOLDER;
  delete attemptEnv.VISCOSITY_UI_SMOKE;
  if (userData) attemptEnv.WEBVIEW2_USER_DATA_FOLDER = userData;
  const record = {
    strategy,
    environment: Object.fromEntries(
      [
        "APPDATA",
        "LOCALAPPDATA",
        "TEMP",
        "VISCOSITY_DATA_DIR",
        "WEBVIEW2_USER_DATA_FOLDER",
        "WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS",
      ].map((key) => [key, attemptEnv[key] ?? null]),
    ),
    error: null,
    processes: [],
    activePorts: [],
  };
  report.attempts.push(record);

  await writeFile(attemptEnv.VC_EDGE_LOG, "");
  const log = openSync(driverLog, "a");
  let child;
  try {
    child = spawn(
      "tauri-driver.exe",
      [
        "--port",
        String(port),
        "--native-port",
        String(nativePort),
        "--native-driver",
        resolve("target/debug/edge-driver-log.exe"),
      ],
      { env: attemptEnv, windowsHide: true, stdio: ["ignore", log, log] },
    );
  } finally {
    closeSync(log);
  }
  let launchError;
  child.on("error", (error) => {
    launchError = error;
  });

  // Capture while EdgeDriver is attempting to start the browser, before it can reap it.
  const observed = new Map();
  const portsObserved = new Map();
  const sample = async () => {
    const processes = await collectProcesses();
    for (const item of processes)
      observed.set(item.ProcessId ?? item.error, item);
    for (const port of await inspectPorts(processes, userData, attemptEnv)) {
      const existed = portsObserved.get(port.path)?.exists ?? false;
      portsObserved.set(port.path, { ...port, exists: existed || port.exists });
    }
  };
  let sampleTask = Promise.resolve();
  const sampler = setInterval(() => {
    sampleTask = sampleTask.then(sample);
  }, 5000);
  let driver;
  const timeout = new AbortController();
  try {
    const deadline = Date.now() + 30_000;
    for (;;) {
      if (launchError) throw launchError;
      if (child.exitCode !== null)
        throw new Error(`tauri-driver exited ${child.exitCode}`);
      const ready = await fetch(endpoint + "/status", {
        signal: AbortSignal.timeout(1000),
      }).then(
        (res) => res.ok,
        () => false,
      );
      if (ready) break;
      if (Date.now() > deadline) throw new Error("tauri-driver did not start");
      await delay(150);
    }
    driver = await Promise.race([
      new webdriver.Builder()
        .usingServer(endpoint)
        .withCapabilities({
          browserName: "wry",
          "tauri:options": {
            application: app,
            args: [fixture],
            ...(userData
              ? { webviewOptions: { userDataFolder: userData } }
              : {}),
          },
        })
        .build(),
      delay(120_000, undefined, { signal: timeout.signal }).then(() => {
        throw new Error("EdgeDriver session did not start within 120 seconds");
      }),
    ]);
    await driver.wait(
      async () =>
        driver.executeScript(
          "return !!document.querySelector('nav[aria-label=Views]')",
        ),
      45_000,
    );
    record.diagnostics = await driver.executeScript(
      "return window.__vcSmoke?.()",
    );
    await writeFile(
      join(output, "win-webdriver-greeting.png"),
      Buffer.from(await driver.takeScreenshot(), "base64"),
    );
    return true;
  } catch (error) {
    record.error = String(error);
    console.error(`${strategy}: ${record.error}`);
    return false;
  } finally {
    timeout.abort();
    clearInterval(sampler);
    await sampleTask;
    await sample();
    record.processes = [...observed.values()];
    record.activePorts = [...portsObserved.values()];
    if (driver) {
      const quitTimeout = new AbortController();
      try {
        await Promise.race([
          driver.quit(),
          delay(10_000, undefined, { signal: quitTimeout.signal }).then(() => {
            throw new Error("Timed out closing the EdgeDriver session");
          }),
        ]);
      } catch (error) {
        console.error(error);
      } finally {
        quitTimeout.abort();
      }
    }
    if (child.pid && child.exitCode === null && child.signalCode === null) {
      const exited = once(child, "exit");
      try {
        execFileSync("taskkill.exe", ["/PID", String(child.pid), "/T", "/F"], {
          windowsHide: true,
          timeout: 10_000,
        });
      } catch (error) {
        console.error("Driver cleanup:", String(error));
        child.kill();
      }
      await exited;
    }
    record.guest = await readFile(manifest, "utf8")
      .then((text) => JSON.parse(text))
      .catch((error) =>
        error.code === "ENOENT" ? null : { error: String(error) },
      );
    await rm(manifest, { force: true });
    await writeFile(
      join(output, "win-webdriver-diagnostics.json"),
      JSON.stringify(report, null, 2),
    );
  }
}

try {
  assert.equal(
    process.platform,
    "win32",
    "The secondary attach check is Windows-only",
  );
  report.applicationExists = await access(app).then(
    () => true,
    () => false,
  );
  assert(report.applicationExists, `Missing desktop executable: ${app}`);
  assert(
    native && runtime,
    "A matching EdgeDriver and installed WebView2 version are required",
  );
  report.driverVersion = execFileSync(native, ["--version"], {
    windowsHide: true,
    encoding: "utf8",
    timeout: 10_000,
  }).trim();
  console.log(
    `${report.driverVersion}; WebView2 ${runtime}; application ${app}`,
  );
  const driverMajor = /\b(\d+)\.\d+\.\d+\.\d+\b/.exec(
    report.driverVersion,
  )?.[1];
  assert.equal(
    driverMajor,
    runtime.split(".")[0],
    "EdgeDriver and WebView2 major versions differ",
  );
  for (const strategy of ["default", "explicit"]) {
    if (await attempt(strategy)) {
      report.strategy = strategy;
      break;
    }
  }
  assert(report.strategy, "Both EdgeDriver profile strategies failed");
} catch (error) {
  report.error = String(error);
  console.error(report.error);
  process.exitCode = 1;
} finally {
  await writeFile(
    join(output, "win-webdriver-diagnostics.json"),
    JSON.stringify(report, null, 2),
  );
  await rm(profile, {
    recursive: true,
    force: true,
    maxRetries: 5,
    retryDelay: 100,
  });
}
