#!/usr/bin/env node
// Measures viscosityd on this machine (docs/PERFORMANCE.md, "Host measurements"):
//   1. event throughput through the WebSocket transport under a burst of agent deltas, alone and
//      with a second client, in its own process, that reads nothing or reads slowly during the
//      burst (host.eventsLost behaviour);
//   2. agents.listSessions with 10,000 stored sessions;
//   3. agents.getSession paging through a session with 100,000 stored events;
//   4. agents.overview with 50 active stand-in agent turns;
//   5. daemon RSS with 0, 10 and 50 active stand-in agent turns, and stand-in process groups
//      (the shell and its `sleep`) left after cancelling them.
// Every wait has a deadline; on any failure the daemon gets SIGTERM (then SIGKILL after 10 s)
// and every stand-in process group still alive is killed.
// Agents are stand-in shell scripts that print Claude Code's stream-json lines; no vendor is
// contacted. Stored sessions and events are written into the daemon's own state.db with
// node:sqlite while the daemon is stopped. Linux and macOS only (shell stand-in, `ps`).
//
// Usage: cargo build --release -p viscosityd && node scripts/measure-performance.mjs
//        [--binary path] [--json out.json]
import crypto from "node:crypto";
import { spawn, spawnSync } from "node:child_process";
import { once } from "node:events";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { createInterface } from "node:readline";

const repo = path.resolve(
  path.dirname(new URL(import.meta.url).pathname),
  "..",
);
const argument = (name) => {
  const at = process.argv.indexOf(name);
  return at > 0 ? process.argv[at + 1] : undefined;
};
const binary = path.resolve(
  argument("--binary") ?? path.join(repo, "target/release/viscosityd"),
);
const BURST = 200_000;
const SESSIONS = 10_000;
const EVENTS = 100_000;
const AGENTS = [10, 50];
// viscosityd takes VISCOSITYD_TOKEN only when it has at least 32 characters.
const TOKEN = crypto.randomBytes(24).toString("hex");

if (process.platform === "win32") {
  console.error(
    "measure-performance: Linux and macOS only (shell stand-in agents, ps).",
  );
  process.exit(1);
}
if (!fs.existsSync(binary)) {
  console.error(
    `No daemon at ${binary}. Build it: cargo build --release -p viscosityd`,
  );
  process.exit(1);
}

const scratch = fs.mkdtempSync(path.join(os.tmpdir(), "vc-measure-"));
const daemons = new Set();
const groups = new Set();
const clients = new Set();
const alive = (pgid) => {
  try {
    process.kill(-pgid, 0);
    return true;
  } catch {
    return false;
  }
};
const killGroups = () => {
  for (const pgid of groups) if (alive(pgid)) process.kill(-pgid, "SIGKILL");
};
// Last resort only: the normal and failure paths stop the daemon with SIGTERM first.
process.on("exit", () => {
  for (const daemon of daemons) daemon.kill("SIGKILL");
  for (const child of clients) child.kill("SIGKILL");
  killGroups();
  fs.rmSync(scratch, { recursive: true, force: true });
});

const median = (values) => {
  const sorted = [...values].sort((a, b) => a - b);
  return sorted[Math.floor(sorted.length / 2)];
};
const ms = (value) => Math.round(value * 10) / 10;
const sleep = (delay) => new Promise((resolve) => setTimeout(resolve, delay));
/** Rejects when `promise` has not settled within `limit` ms. */
function deadline(promise, limit, what) {
  let timer;
  return Promise.race([
    promise,
    new Promise((_, reject) => {
      timer = setTimeout(
        () => reject(new Error(`${what}: no answer within ${limit} ms`)),
        limit,
      );
    }),
  ]).finally(() => clearTimeout(timer));
}

async function stopChild(child) {
  if (child.exitCode !== null || child.signalCode !== null) return;
  const exited = once(child, "exit");
  child.kill("SIGTERM");
  try {
    await deadline(exited, 10_000, "daemon stop");
  } catch {
    child.kill("SIGKILL");
    await exited;
  }
}

async function startDaemon(data, root) {
  const child = spawn(binary, ["--data-dir", data, "--root", root], {
    env: { ...process.env, VISCOSITYD_TOKEN: TOKEN },
    stdio: ["ignore", "pipe", "inherit"],
  });
  daemons.add(child);
  const lines = createInterface({ input: child.stdout });
  const [first] = await deadline(
    once(lines, "line"),
    15_000,
    "viscosityd reporting its port",
  );
  const port = JSON.parse(first).port;
  return {
    child,
    port,
    async stop() {
      await stopChild(child);
      daemons.delete(child);
    },
  };
}

class Client {
  static async open(port) {
    const client = new Client(new WebSocket(`ws://127.0.0.1:${port}/rpc`));
    await deadline(once(client.socket, "open"), 15_000, "WebSocket open");
    client.socket.send(JSON.stringify({ type: "auth", token: TOKEN }));
    await client.next((message) => message.type === "ready");
    return client;
  }
  constructor(socket) {
    this.socket = socket;
    this.id = 0;
    this.pending = new Map();
    this.waiters = new Set();
    this.listeners = new Set();
    socket.addEventListener("message", ({ data }) => {
      const message = JSON.parse(data);
      if (message.id !== undefined && this.pending.has(message.id)) {
        const { resolve, reject, method } = this.pending.get(message.id);
        this.pending.delete(message.id);
        if (message.ok) resolve({ result: message.result, bytes: data.length });
        else reject(new Error(`${method}: ${JSON.stringify(message.error)}`));
        return;
      }
      for (const listener of this.listeners) listener(message);
      for (const waiter of this.waiters) waiter(message);
    });
  }
  next(test, limit = 30_000) {
    let waiter;
    return deadline(
      new Promise((resolve) => {
        waiter = (message) => {
          if (!test(message)) return;
          resolve(message);
        };
        this.waiters.add(waiter);
      }),
      limit,
      "waiting for an event",
    ).finally(() => this.waiters.delete(waiter));
  }
  sized(method, params = {}) {
    const id = ++this.id;
    return deadline(
      new Promise((resolve, reject) => {
        this.pending.set(id, { resolve, reject, method });
        this.socket.send(JSON.stringify({ id, method, params }));
      }),
      120_000,
      method,
    ).finally(() => this.pending.delete(id));
  }
  async call(method, params = {}) {
    return (await this.sized(method, params)).result;
  }
  close() {
    this.socket.close();
  }
}

/** A Claude Code stand-in: "burst" prints the burst file, "hang" starts a turn and waits. */
function standIn(dir) {
  const burst = path.join(dir, "burst.ndjson");
  const lines = [
    { type: "system", subtype: "init", session_id: "measure" },
    {
      type: "stream_event",
      event: { type: "message_start", message: { id: "m" } },
    },
  ].map((line) => JSON.stringify(line));
  const delta = JSON.stringify({
    type: "stream_event",
    event: {
      type: "content_block_delta",
      delta: { type: "text_delta", text: "x".repeat(32) },
    },
  });
  const tail = [
    {
      type: "assistant",
      message: { id: "m", content: [{ type: "text", text: "done" }] },
    },
    { type: "result", is_error: false },
  ].map((line) => JSON.stringify(line));
  fs.writeFileSync(
    burst,
    [...lines, ...Array(BURST).fill(delta), ...tail, ""].join("\n"),
  );
  const pids = path.join(dir, "pids");
  fs.mkdirSync(pids);
  const script = path.join(dir, "agent");
  fs.writeFileSync(
    script,
    [
      "#!/bin/sh",
      "input=$(cat)",
      `if [ "$input" = "burst" ]; then cat '${burst}'; exit 0; fi`,
      `printf '%s\\n' '${lines[0]}' '${lines[1]}'`,
      // The daemon starts each agent in its own process group; record it.
      `ps -o pgid= -p $$ | tr -d ' ' > '${pids}'/$$`,
      "while :; do sleep 600; done",
      "",
    ].join("\n"),
    { mode: 0o755 },
  );
  return { script, pids };
}

async function prepare(client, root, agent) {
  const workspace = await client.call("workspace.open", { path: root });
  await client.call("settings.set", {
    scope: "user",
    key: "agents.claude.executable",
    value: agent,
  });
  await client.call("settings.set", {
    scope: "user",
    key: "orchestrator.maxConcurrentProcesses",
    value: 64,
  });
  return workspace.id;
}

const createSession = async (client, workspaceId) =>
  (
    await client.call("agents.createSession", {
      workspaceId,
      adapterId: "claude-code",
      permissionMode: "plan",
      model: null,
    })
  ).id;

function rssKiB(pid) {
  const ps = spawnSync("ps", ["-o", "rss=", "-p", String(pid)], {
    encoding: "utf8",
  });
  if (ps.status !== 0) throw new Error(`ps failed: ${ps.stderr}`);
  return Number(ps.stdout.trim());
}

// The second client runs in its own Node process so that its stalls cannot slow the reader.
// It blocks its event loop (and so reads nothing) by polling a release file synchronously.
const SECOND_CLIENT = `
import fs from "node:fs";
const { port, token, session, mode, release } = JSON.parse(
  process.env.VC_MEASURE_CLIENT,
);
const socket = new WebSocket("ws://127.0.0.1:" + port + "/rpc");
const view = new Int32Array(new SharedArrayBuffer(4));
const released = () => fs.existsSync(release);
const block = (limit) => {
  const until = Date.now() + limit;
  while (Date.now() < until && !released()) Atomics.wait(view, 0, 0, 20);
};
let deltas = 0, notices = 0, lost = 0, last = Date.now(), answered = false;
socket.addEventListener("message", ({ data }) => {
  const message = JSON.parse(data);
  last = Date.now();
  if (message.type === "ready") {
    fs.writeSync(1, "ready\\n");
    setTimeout(run, 0);
    return;
  }
  if (message.id === 1) { answered = message.ok === true; return; }
  if (message.event === "host.eventsLost") { notices++; lost += message.payload.count; }
  if (message.event === "agents.event" && message.payload.sessionId === session
      && message.payload.event.type === "assistantDelta") deltas++;
});
socket.addEventListener("open", () => socket.send(JSON.stringify({ type: "auth", token })));
async function run() {
  if (mode === "stall") {
    // Read nothing until the main process says the burst is over.
    block(Infinity);
  } else {
    // Read in short gaps between 1.5 s stalls, under the daemon's 2 s write timeout.
    while (!released()) {
      block(1500);
      await new Promise((resolve) => setTimeout(resolve, 20));
    }
  }
  last = Date.now();
  const drained = setInterval(() => {
    if (Date.now() - last < 1000) return;
    clearInterval(drained);
    if (socket.readyState === 1)
      socket.send(JSON.stringify({ id: 1, method: "host.hello", params: {} }));
    setTimeout(() => {
      const open = socket.readyState === 1 && answered;
      fs.writeSync(1, JSON.stringify({ deltas, notices, lost, open }) + "\\n");
      process.exit(0);
    }, 1000);
  }, 200);
}
`;

/** Starts the second client; resolves once it is authenticated and stalling or reading slowly. */
async function secondClient(port, session, mode) {
  const file = path.join(scratch, "second-client.mjs");
  const release = path.join(scratch, `release-${session}`);
  fs.writeFileSync(file, SECOND_CLIENT);
  const child = spawn(process.execPath, [file], {
    // The token goes through the environment, which other accounts cannot read, not argv.
    env: {
      ...process.env,
      VC_MEASURE_CLIENT: JSON.stringify({
        port,
        token: TOKEN,
        session,
        mode,
        release,
      }),
    },
    stdio: ["ignore", "pipe", "inherit"],
  });
  clients.add(child);
  child.on("exit", () => clients.delete(child));
  const lines = createInterface({ input: child.stdout })[
    Symbol.asyncIterator
  ]();
  try {
    const ready = await deadline(lines.next(), 15_000, "second client start");
    if (ready.value !== "ready") throw new Error("second client did not start");
  } catch (error) {
    child.kill("SIGKILL");
    throw error;
  }
  return {
    async finish() {
      fs.writeFileSync(release, "");
      try {
        const { value } = await deadline(lines.next(), 60_000, "second client");
        return JSON.parse(value);
      } finally {
        child.kill("SIGKILL");
      }
    },
  };
}

/**
 * One burst of agent deltas read by `client`, with no second client ("none"), or one that
 * reads nothing ("stall") or reads slowly ("slow"). The burst ends at turnCompleted; if the
 * reader was sent host.eventsLost, turnCompleted may be among the lost events, so the session's
 * status is also polled.
 */
async function measureBurst(port, client, workspaceId, mode) {
  const session = await createSession(client, workspaceId);
  const second =
    mode === "none" ? undefined : await secondClient(port, session, mode);
  await sleep(200);
  let deltas = 0;
  let lostOnReader = 0;
  let polling = false;
  let listener;
  const started = performance.now();
  const finished = new Promise((resolve, reject) => {
    const poll = async () => {
      try {
        for (;;) {
          const { session: state } = await client.call("agents.getSession", {
            sessionId: session,
            limit: 1,
          });
          if (state.status !== "running") return resolve();
          await sleep(250);
        }
      } catch (error) {
        reject(error);
      }
    };
    listener = (message) => {
      if (message.event === "host.eventsLost") {
        lostOnReader += message.payload.count;
        if (!polling) {
          polling = true;
          void poll();
        }
      }
      if (
        message.event !== "agents.event" ||
        message.payload.sessionId !== session
      )
        return;
      if (message.payload.event.type === "assistantDelta") deltas++;
      if (message.payload.event.type === "turnCompleted") resolve();
    };
    client.listeners.add(listener);
  });
  try {
    await client.call("agents.send", { sessionId: session, text: "burst" });
    await deadline(finished, 180_000, `burst (${mode})`);
  } finally {
    client.listeners.delete(listener);
  }
  const seconds = (performance.now() - started) / 1000;
  const other = second ? await second.finish() : undefined;
  return {
    secondClient: mode,
    burstDeltas: BURST,
    readerDeltas: deltas,
    readerLostCount: lostOnReader,
    seconds: Math.round(seconds * 100) / 100,
    eventsPerSecond: Math.round(deltas / seconds),
    secondDeltas: other?.deltas ?? null,
    secondEventsLostNotices: other?.notices ?? null,
    secondEventsLostCount: other?.lost ?? null,
    secondConnectionAnswersAfterwards: other?.open ?? null,
  };
}

function seed(dbFile, workspaceId, root) {
  // node:sqlite is flagged experimental in Node 22; the warning it prints is expected.
  const { DatabaseSync } = process.getBuiltinModule("node:sqlite");
  const db = new DatabaseSync(dbFile);
  const now = Date.now();
  db.exec("BEGIN");
  const session = db.prepare(
    "INSERT INTO agent_sessions (id,workspace_id,adapter_id,title,permission_mode,cwd,status,created_at,updated_at,last_seq) VALUES (?,?,'claude-code',?,'plan',?,'idle',?,?,?)",
  );
  for (let n = 0; n < SESSIONS; n++) {
    const at = new Date(now - n * 60_000).toISOString();
    session.run(
      `seed-${n}`,
      workspaceId,
      `Seeded session ${n}`,
      root,
      at,
      at,
      n === 0 ? EVENTS : 0,
    );
  }
  const event = db.prepare(
    "INSERT INTO agent_events (session_id,seq,ts,kind,payload_json) VALUES ('seed-0',?,?,?,?)",
  );
  const ts = new Date(now).toISOString();
  for (let seq = 1; seq <= EVENTS; seq++) {
    const payload =
      seq % 10 === 1
        ? { type: "userMessage", text: `Prompt ${seq}`, context: [] }
        : {
            type: "assistantMessage",
            messageId: `m${seq}`,
            text: "y".repeat(200),
          };
    event.run(seq, ts, payload.type, JSON.stringify(payload));
  }
  db.exec("COMMIT");
  db.close();
}

async function measureStore() {
  const data = path.join(scratch, "store-data");
  const root = path.join(scratch, "store-root");
  fs.mkdirSync(root, { recursive: true });
  let daemon = await startDaemon(data, root);
  let client = await Client.open(daemon.port);
  const workspace = await client.call("workspace.open", { path: root });
  client.close();
  await daemon.stop();
  const seedStarted = performance.now();
  seed(path.join(data, "state.db"), workspace.id, root);
  const seedSeconds = (performance.now() - seedStarted) / 1000;
  const restarted = performance.now();
  daemon = await startDaemon(data, root);
  client = await Client.open(daemon.port);
  const startMs = performance.now() - restarted;
  const list = [];
  let listBytes = 0;
  let listed = 0;
  for (let run = 0; run < 5; run++) {
    const at = performance.now();
    const { result, bytes } = await client.sized("agents.listSessions", {
      workspaceId: workspace.id,
    });
    list.push(performance.now() - at);
    listBytes = bytes;
    listed = result.sessions.length;
  }
  const page = async (limit) => {
    const runs = [];
    for (let run = 0; run < 5; run++) {
      const at = performance.now();
      const { events } = await client.call("agents.getSession", {
        sessionId: "seed-0",
        limit,
      });
      runs.push(performance.now() - at);
      if (events.length !== limit)
        throw new Error(`page of ${limit} returned ${events.length}`);
    }
    return ms(median(runs));
  };
  const newest1000 = await page(1000);
  const newest5000 = await page(5000);
  const walked = performance.now();
  let before;
  let pages = 0;
  let seen = 0;
  for (;;) {
    const { events } = await client.call("agents.getSession", {
      sessionId: "seed-0",
      limit: 1000,
      ...(before === undefined ? {} : { beforeSeq: before }),
    });
    if (events.length === 0) break;
    pages++;
    seen += events.length;
    before = events[0].seq;
  }
  const walkMs = performance.now() - walked;
  client.close();
  await daemon.stop();
  if (listed !== SESSIONS)
    throw new Error(`listed ${listed} sessions, expected ${SESSIONS}`);
  if (seen !== EVENTS)
    throw new Error(`paged ${seen} events, expected ${EVENTS}`);
  return {
    seedSeconds: Math.round(seedSeconds * 100) / 100,
    daemonStartWithSeedMs: ms(startMs),
    listSessionsMedianMs: ms(median(list)),
    listSessionsBytes: listBytes,
    newestPage1000MedianMs: newest1000,
    newestPage5000MedianMs: newest5000,
    fullWalkPages: pages,
    fullWalkMs: ms(walkMs),
  };
}

async function measureAgents() {
  const data = path.join(scratch, "agents-data");
  const root = path.join(scratch, "agents-root");
  fs.mkdirSync(root, { recursive: true });
  const agent = standIn(scratch);
  const daemon = await startDaemon(data, root);
  const client = await Client.open(daemon.port);
  const workspaceId = await prepare(client, root, agent.script);
  await sleep(2000);
  const rss = { 0: rssKiB(daemon.child.pid) };
  const sessions = [];
  const overview = {};
  for (const target of AGENTS) {
    while (sessions.length < target) {
      const id = await createSession(client, workspaceId);
      const started = client.next(
        (message) =>
          message.event === "agents.event" &&
          message.payload.sessionId === id &&
          message.payload.event.type === "sessionStarted",
      );
      await client.call("agents.send", { sessionId: id, text: "hang" });
      await started;
      sessions.push(id);
    }
    await sleep(2000);
    rss[target] = rssKiB(daemon.child.pid);
    const runs = [];
    let rows = 0;
    for (let run = 0; run < 10; run++) {
      const at = performance.now();
      const page = await client.call("agents.overview", {});
      runs.push(performance.now() - at);
      rows = page.rows.filter((row) => row.lifecycle === "running").length;
    }
    overview[target] = { medianMs: ms(median(runs)), runningRows: rows };
  }
  const daemonGroup = Number(
    spawnSync("ps", ["-o", "pgid=", "-p", String(daemon.child.pid)], {
      encoding: "utf8",
    }).stdout.trim(),
  );
  const started = fs
    .readdirSync(agent.pids)
    .map((name) =>
      Number(fs.readFileSync(path.join(agent.pids, name), "utf8")),
    );
  for (const pgid of started) {
    // A group shared with the daemon (or an unreadable one) would make the check meaningless.
    if (!(pgid > 1) || pgid === daemonGroup)
      throw new Error(`stand-in process group ${pgid} is not its own`);
    groups.add(pgid);
  }
  const aliveBeforeCancel = started.filter(alive).length;
  for (const id of sessions)
    await client.call("agents.cancel", { sessionId: id });
  await sleep(2000);
  const aliveAfterCancel = started.filter(alive).length;
  const burst = [];
  for (const mode of ["none", "stall", "slow"])
    burst.push(await measureBurst(daemon.port, client, workspaceId, mode));
  client.close();
  await daemon.stop();
  return {
    burst,
    rssKiB: rss,
    overview,
    standInGroupsStarted: started.length,
    standInGroupsAliveBeforeCancel: aliveBeforeCancel,
    standInGroupsAliveAfterCancel: aliveAfterCancel,
  };
}

function machine() {
  const cpus = os.cpus();
  return {
    platform: `${os.type()} ${os.release()} ${os.arch()}`,
    cpu: `${cpus[0]?.model ?? "Unavailable"} (${cpus.length} logical)`,
    memoryGiB: Math.round((os.totalmem() / 2 ** 30) * 10) / 10,
    node: process.version,
    binary: path.relative(repo, binary),
  };
}

let result;
try {
  result = {
    date: new Date().toISOString(),
    machine: machine(),
    store: await measureStore(),
    agents: await measureAgents(),
  };
} finally {
  for (const daemon of daemons) await stopChild(daemon);
  daemons.clear();
  for (const child of clients) child.kill("SIGKILL");
  killGroups();
}
const out = argument("--json");
if (out) fs.writeFileSync(out, JSON.stringify(result, null, 2) + "\n");
console.log(JSON.stringify(result, null, 2));
