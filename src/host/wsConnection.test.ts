import { afterEach, expect, test, vi } from "vitest";
import { WebSocketServer } from "ws";
import { once } from "node:events";
import { wsConnection } from "./wsConnection";
import type { WsConnection } from "./wsConnection";

let server: WebSocketServer | undefined;
let client: WsConnection | undefined;

async function fixture() {
  server = new WebSocketServer({ host: "127.0.0.1", port: 0 });
  await once(server, "listening");
  const address = server.address();
  if (!address || typeof address === "string")
    throw new Error("Missing test port");
  const connected = once(server, "connection");
  client = wsConnection(`ws://127.0.0.1:${address.port}/rpc`, "test-token");
  const [socket] = (await connected) as [import("ws").WebSocket];
  expect(JSON.parse(String((await once(socket, "message"))[0]))).toEqual({
    type: "auth",
    token: "test-token",
  });
  const ready = new Promise<void>((resolve) =>
    client?.onStateChange((state) => {
      if (state === "ready") resolve();
    }),
  );
  socket.send(JSON.stringify({ type: "ready" }));
  await ready;
  return { socket, connection: client };
}

afterEach(async () => {
  vi.useRealTimers();
  client?.close();
  for (const socket of server?.clients ?? []) socket.terminate();
  if (server)
    await new Promise<void>((resolve) => server?.close(() => resolve()));
});

test("correlates out-of-order responses and handles RPC errors", async () => {
  const { socket, connection } = await fixture();
  const ids: number[] = [];
  socket.on("message", (frame) => {
    ids.push(JSON.parse(String(frame)).id);
    if (ids.length === 2) {
      socket.send(
        JSON.stringify({
          id: ids[1],
          ok: false,
          error: { code: "not_found", message: "Missing" },
        }),
      );
      socket.send(
        JSON.stringify({
          id: ids[0],
          ok: true,
          result: { values: { key: true } },
        }),
      );
    }
  });
  const first = connection.call("settings.getAll", { scope: "user" });
  const second = connection.call("workspace.open", { path: "/gone" });
  await expect(second).rejects.toMatchObject({
    name: "HostError",
    code: "not_found",
  });
  await expect(first).resolves.toEqual({ values: { key: true } });
});

test("times out a pending request after 30 seconds", async () => {
  const { connection } = await fixture();
  vi.useFakeTimers();
  const result = expect(
    connection.call("host.hello", {}),
  ).rejects.toMatchObject({ code: "timeout" });
  await vi.advanceTimersByTimeAsync(30_000);
  await result;
});

test("rejects all pending requests when the socket closes", async () => {
  const { socket, connection } = await fixture();
  const results = ["one", "two"].map((path) =>
    expect(connection.call("workspace.open", { path })).rejects.toMatchObject({
      code: "unavailable",
    }),
  );
  socket.close();
  await Promise.all(results);
  expect(connection.state).toBe("closed");
});
