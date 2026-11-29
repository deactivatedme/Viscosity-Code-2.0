import { execFileSync } from "node:child_process";
import { mkdir, mkdtemp, readFile, writeFile, chmod } from "node:fs/promises";
import { join, resolve } from "node:path";

export async function createFixture(output, logName = "app-stderr.log") {
  const windows = process.platform === "win32";
  await mkdir(output, { recursive: true });
  await mkdir("tmp", { recursive: true });
  const profile = await mkdtemp(resolve("tmp", "ui-smoke-"));
  const app = resolve(
    process.env.VISCOSITY_DESKTOP_BINARY ??
      `target/debug/viscosity-code-desktop${windows ? ".exe" : ""}`,
  );
  const fixture = join(profile, "workspace");
  const manifest = join(profile, "guest.json");
  const appLog = join(output, logName);
  for (const leaf of [
    "workspace",
    "data",
    "local",
    "config",
    "cache",
    "home",
  ]) {
    await mkdir(join(profile, leaf));
  }
  await writeFile(appLog, "");
  const env = {
    ...process.env,
    XDG_DATA_HOME: join(profile, "data"),
    XDG_CONFIG_HOME: join(profile, "config"),
    XDG_CACHE_HOME: join(profile, "cache"),
    XDG_RUNTIME_DIR: profile,
    VISCOSITY_SMOKE_DIAGNOSTICS: manifest,
    VISCOSITY_DATA_DIR: join(profile, "data"),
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

  return {
    profile,
    app,
    fixture,
    manifest,
    env,
    source,
    executable: windows ? shim : agent,
  };
}
