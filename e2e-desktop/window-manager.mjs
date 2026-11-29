import { execFileSync, spawn } from "node:child_process";
import { setTimeout as wait } from "node:timers/promises";

// Xvfb has no window manager, so maximize requests are ignored. Start a light one
// when it is installed so the title bar's Maximize/Restore can be verified.
const candidates = [
  ["openbox", []],
  ["xfwm4", ["--compositor=off", "--sm-client-disable"]],
  ["metacity", ["--no-composite"]],
];

function installed(name) {
  try {
    execFileSync("which", [name], { stdio: "ignore" });
    return true;
  } catch {
    return false;
  }
}

export async function startWindowManager() {
  if (process.platform !== "linux" || !process.env.DISPLAY) return null;
  for (const [name, args] of candidates) {
    if (!installed(name)) continue;
    const child = spawn(name, args, { stdio: "ignore" });
    let failed = false;
    child.on("error", () => {
      failed = true;
    });
    await wait(600);
    if (failed || child.exitCode !== null) continue;
    return {
      name,
      stop() {
        if (child.exitCode === null && child.signalCode === null) child.kill();
      },
    };
  }
  return null;
}
