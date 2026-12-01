import { spawn, execFile } from "node:child_process";
import type { ChildProcess } from "node:child_process";
import { once } from "node:events";
import { createWriteStream } from "node:fs";
import { mkdir, readFile, writeFile } from "node:fs/promises";
import { createConnection, createServer } from "node:net";
import { join } from "node:path";
import { setTimeout as wait } from "node:timers/promises";
import { promisify } from "node:util";
import { stop } from "./daemon";

const exec = promisify(execFile);
export async function highPort() {
  const server = createServer().listen(0, "127.0.0.1");
  await once(server, "listening");
  const address = server.address();
  await new Promise<void>((resolve, reject) =>
    server.close((error) => (error ? reject(error) : resolve())),
  );
  if (!address || typeof address === "string" || address.port <= 1024)
    throw Error("Fixture requires a high loopback port");
  return address.port;
}

/**
 * The sshd processes serving open connections. Each is its own session, so the signal to
 * the listener's process group does not reach them and their connections would stay up.
 */
async function transports(pid: number, found: number[] = []) {
  const children = await readFile(
    `/proc/${pid}/task/${pid}/children`,
    "utf8",
  ).catch(() => "");
  for (const child of children.split(/\s+/).filter(Boolean).map(Number)) {
    await transports(child, found);
    const name = await readFile(`/proc/${child}/comm`, "utf8").catch(() => "");
    if (name.startsWith("sshd")) found.push(child);
  }
  return found;
}

export class PrivateSshd {
  private child?: ChildProcess;
  readonly home: string;
  readonly key: string;
  readonly username: string;
  constructor(
    readonly root: string,
    readonly port: number,
    username: string,
  ) {
    this.home = join(root, "home");
    this.key = join(root, "client");
    this.username = username;
  }
  static async create(root: string) {
    const { stdout } = await exec("id", ["-un"]);
    const fixture = new PrivateSshd(root, await highPort(), stdout.trim());
    await mkdir(join(fixture.home, ".ssh"), { recursive: true });
    await Promise.all(
      ["host", "host-rotated", "client"].map((name) =>
        exec(
          "ssh-keygen",
          ["-q", "-t", "ed25519", "-N", "", "-f", join(root, name)],
          { env: { ...process.env, HOME: fixture.home } },
        ),
      ),
    );
    await writeFile(
      join(root, "authorized"),
      await readFile(fixture.key + ".pub"),
    );
    try {
      await fixture.start();
    } catch (error) {
      await fixture.stop();
      throw error;
    }
    return fixture;
  }
  async fingerprint(rotated = false) {
    const { stdout } = await exec(
      "ssh-keygen",
      ["-lf", join(this.root, rotated ? "host-rotated.pub" : "host.pub")],
      { env: { ...process.env, HOME: this.home } },
    );
    const fingerprint = stdout.split(/\s+/)[1];
    if (!fingerprint?.startsWith("SHA256:"))
      throw Error("Fixture did not generate a SHA256 fingerprint");
    return fingerprint;
  }
  async start(rotated = false) {
    await this.stop();
    const config = join(this.root, "sshd_config");
    const log = join(this.root, "sshd.log");
    await writeFile(
      config,
      [
        `Port ${this.port}`,
        "ListenAddress 127.0.0.1",
        `HostKey ${join(this.root, rotated ? "host-rotated" : "host")}`,
        `AuthorizedKeysFile ${join(this.root, "authorized")}`,
        `AllowUsers ${this.username}`,
        `PidFile ${join(this.root, "sshd.pid")}`,
        "PubkeyAuthentication yes",
        "PasswordAuthentication no",
        "KbdInteractiveAuthentication no",
        "UsePAM no",
        "StrictModes no",
        "PermitUserRC no",
        "PermitUserEnvironment no",
        "AllowTcpForwarding local",
        "AllowAgentForwarding no",
        "X11Forwarding no",
        `SetEnv HOME=${this.home}`,
        "Subsystem sftp internal-sftp",
      ].join("\n") + "\n",
    );
    const child = spawn("/usr/sbin/sshd", ["-D", "-e", "-f", config], {
      env: { ...process.env, HOME: this.home },
      detached: true,
      stdio: ["ignore", "ignore", "pipe"],
    });
    this.child = child;
    child.stderr.pipe(createWriteStream(log));
    let failure: Error | undefined;
    child.once("error", (error) => {
      failure = error;
    });
    for (let i = 0; i < 100; i++) {
      if (failure) throw failure;
      if (child.exitCode !== null || child.signalCode !== null) break;
      if (
        await new Promise<boolean>((resolve) => {
          const socket = createConnection({
            host: "127.0.0.1",
            port: this.port,
          });
          socket.on("error", () => resolve(false));
          socket.on("connect", () => {
            socket.destroy();
            resolve(true);
          });
        })
      )
        return;
      await wait(20);
    }
    throw Error(`Private sshd did not listen: ${await readFile(log, "utf8")}`);
  }
  /** A persistent helper outlives its SSH session: end the one recorded in this home. */
  async stopDaemon() {
    try {
      const record = JSON.parse(
        await readFile(
          join(this.home, ".viscosity-code/daemon/daemon.json"),
          "utf8",
        ),
      ) as { pid?: unknown };
      if (typeof record.pid === "number") process.kill(record.pid, "SIGTERM");
    } catch {
      // No record or no such process: nothing is running.
    }
  }
  async stop() {
    const child = this.child;
    this.child = undefined;
    if (!child?.pid) return;
    for (const pid of await transports(child.pid)) {
      try {
        process.kill(pid, "SIGTERM");
      } catch {
        // It ended by itself.
      }
    }
    try {
      process.kill(-child.pid, "SIGTERM");
    } catch (error) {
      if (!(
        error &&
        typeof error === "object" &&
        "code" in error &&
        error.code === "ESRCH"
      ))
        throw error;
    }
    await stop(child);
  }
}
