import { wsConnection } from "../src/host/wsConnection";
import { PROTOCOL_VERSION } from "../src/protocol/methods";
import { spawn } from "node:child_process";
import type { ChildProcess } from "node:child_process";
import { randomBytes } from "node:crypto";
import { once } from "node:events";
import { createWriteStream } from "node:fs";
import { resolve } from "node:path";
import { createInterface } from "node:readline";
import { setTimeout as wait } from "node:timers/promises";
import { reportTeardown } from "./cleanup";

export async function stop(child: ChildProcess) {
  if (child.exitCode !== null || child.signalCode !== null || !child.pid)
    return;
  const exited = once(child, "exit");
  const controller = new AbortController();
  try {
    child.kill("SIGTERM");
    if (
      !(await Promise.race([
        exited.then(() => true),
        wait(4000, false, { signal: controller.signal }),
      ]))
    ) {
      reportTeardown(
        `[e2e teardown] PID ${child.pid} did not exit after SIGTERM, sending SIGKILL`,
      );
      child.kill("SIGKILL");
      if (
        !(await Promise.race([
          exited.then(() => true),
          wait(4000, false, { signal: controller.signal }),
        ]))
      ) {
        throw new Error(`PID ${child.pid} did not exit after SIGKILL`);
      }
    }
  } finally {
    controller.abort();
  }
}

export type BrowserProfile = { layout: "ide" | "chat"; theme: string };
export const ideInk: BrowserProfile = { layout: "ide", theme: "ink" };

export async function startDaemon(
  root: string,
  data: string,
  log: string,
  env: NodeJS.ProcessEnv = {},
  flags: string[] = [],
  profile: BrowserProfile | null = ideInk,
) {
  const token = randomBytes(32).toString("hex");
  const processHandle = spawn(
    resolve("target/debug/viscosityd"),
    [
      "--port",
      "0",
      "--root",
      root,
      "--allow-origin",
      "http://localhost:4173",
      "--data-dir",
      data,
      ...flags,
    ],
    {
      env: { ...process.env, ...env, VISCOSITYD_TOKEN: token },
      stdio: ["ignore", "pipe", "pipe"],
    },
  );
  processHandle.stderr.pipe(createWriteStream(log));
  const lines = createInterface({ input: processHandle.stdout });
  try {
    const signal = AbortSignal.timeout(10_000);
    const [line] = await Promise.race([
      once(lines, "line", { signal }),
      once(processHandle, "exit", { signal }).then(([code]) => {
        throw new Error(`Daemon exited before listening (${code})`);
      }),
    ]);
    const listening = JSON.parse(String(line)) as {
      type: string;
      port: number;
      protocolVersion: number;
      tokenFile: string | null;
    };
    if (
      listening.type !== "listening" ||
      !Number.isInteger(listening.port) ||
      listening.protocolVersion !== PROTOCOL_VERSION ||
      listening.tokenFile !== null
    ) {
      throw new Error("Daemon returned an invalid listening announcement");
    }
    const endpoint = `ws://127.0.0.1:${listening.port}/rpc`;
    if (profile) {
      const host = wsConnection(endpoint, token);
      try {
        await host.call("settings.set", {
          scope: "user",
          key: "layout.mode",
          value: profile.layout,
        });
        await host.call("settings.set", {
          scope: "user",
          key: "appearance.theme",
          value: profile.theme,
        });
      } finally {
        host.close();
      }
    }
    return {
      processHandle,
      endpoint,
      token,
    };
  } catch (error) {
    await stop(processHandle);
    throw error;
  } finally {
    lines.close();
  }
}
