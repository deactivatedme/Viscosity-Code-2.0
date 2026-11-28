import { spawn, spawnSync } from "node:child_process";
import type { ChildProcess } from "node:child_process";
import { createWriteStream } from "node:fs";
import { mkdir, mkdtemp, rm, writeFile } from "node:fs/promises";
import { join, resolve } from "node:path";
import { createInterface } from "node:readline";
import { stripVTControlCharacters } from "node:util";

import { startDaemon, stop } from "./daemon";
import { unavailableSshFixture } from "./tools";
import { PrivateSshd } from "./sshdFixture";

export default async function setup() {
  const tmp = resolve("tmp");
  await mkdir(join(tmp, "shots"), { recursive: true });
  const setupLog = join(tmp, "m1-e2e-setup.log");
  await rm(setupLog, { force: true });
  const dir = await mkdtemp(join(tmp, "m1-e2e-"));
  const repo = join(dir, "workspace");
  const children: ChildProcess[] = [];
  let sshd: PrivateSshd | undefined;
  const cleanup = async () => {
    await Promise.all(children.map(stop));
    await sshd?.stop();
    await rm(dir, { recursive: true, force: true });
  };

  try {
    await mkdir(join(repo, "src"), { recursive: true });
    await writeFile(join(repo, "README.md"), "# Test workspace\n");
    await writeFile(join(repo, "src", "index.ts"), "export {};\n");
    const daemon = await startDaemon(
      repo,
      join(dir, "data"),
      join(tmp, "m1-e2e-daemon.log"),
    );
    children.push(daemon.processHandle);

    const vite = spawn(
      process.execPath,
      [
        resolve("node_modules/vite/bin/vite.js"),
        "preview",
        "--port",
        "4173",
        "--strictPort",
      ],
      {
        stdio: ["ignore", "pipe", "pipe"],
      },
    );
    children.push(vite);
    const preview = createWriteStream(join(tmp, "m1-e2e-preview.log"));
    vite.stdout.pipe(preview);
    vite.stderr.pipe(preview);
    const viteLines = createInterface({ input: vite.stdout });
    await new Promise<void>((resolveReady, reject) => {
      const timer = setTimeout(
        () => reject(new Error("Vite preview startup timed out")),
        10_000,
      );
      function done(error?: Error) {
        clearTimeout(timer);
        viteLines.close();
        if (error) reject(error);
        else resolveReady();
      }
      viteLines.on("line", (line) => {
        // CI forces color, including inside the URL that Vite prints.
        if (stripVTControlCharacters(line).includes("http://localhost:4173/"))
          done();
      });
      vite.once("error", done);
      vite.once("exit", (code) =>
        done(new Error(`Vite preview exited (${code})`)),
      );
    });

    if (!unavailableSshFixture()) {
      const build = spawnSync(
        "cargo",
        ["build", "--release", "-p", "viscosityd"],
        { stdio: "inherit" },
      );
      if (build.error) throw build.error;
      if (build.status !== 0)
        throw Error("Building the isolated SSH test helper failed");
      sshd = await PrivateSshd.create(join(dir, "private-sshd"));
      process.env.P4_SSHD = JSON.stringify({
        port: sshd.port,
        username: sshd.username,
        home: sshd.home,
        key: sshd.key,
        fingerprint: await sshd.fingerprint(),
      });
    }
    process.env.M1_WORKSPACE = repo;
    process.env.M1_ENDPOINT = daemon.endpoint;
    process.env.M1_TOKEN = daemon.token;
    return cleanup;
  } catch (error) {
    const detail =
      error instanceof Error ? (error.stack ?? error.message) : String(error);
    const message = `Playwright globalSetup failed: ${detail}`;
    console.error(message);
    try {
      await writeFile(setupLog, message + "\n");
    } finally {
      await cleanup();
    }
    throw error;
  }
}
