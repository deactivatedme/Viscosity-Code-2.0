import type { ErrorCode } from "../protocol/generated/ErrorCode";
import type { Methods } from "../protocol/methods";
import { eventListeners, HostError } from "./connection";
import type { HostConnection } from "./connection";

export type ConnectionState = "connecting" | "ready" | "closed";
export interface WsConnection extends HostConnection {
  kind: "ws";
  readonly state: ConnectionState;
  onStateChange(handler: (state: ConnectionState) => void): () => void;
}

interface Pending {
  frame: string;
  resolve(value: unknown): void;
  reject(error: HostError): void;
  timer: ReturnType<typeof setTimeout>;
}

const CALL_TIMEOUT = 30_000;
/** Joining waits for the Codeshare host to accept (up to two minutes). */
const LONG_CALLS: Partial<Record<keyof Methods, number>> = {
  "share.join": 150_000,
  "share.reconnect": 60_000,
};

export function wsConnection(url: string, token: string): WsConnection {
  const socket = new WebSocket(url);
  const events = eventListeners();
  const observers = new Set<(state: ConnectionState) => void>();
  const pending = new Map<number, Pending>();
  let state: ConnectionState = "connecting";
  let nextId = 1;
  let closedError = new HostError("unavailable", "Host connection is closed");

  function setState(nextState: ConnectionState) {
    if (state === nextState) return;
    state = nextState;
    for (const observer of observers) observer(state);
  }

  function finish(message: string, code: ErrorCode = "unavailable") {
    closedError = new HostError(code, message);
    for (const request of pending.values()) {
      clearTimeout(request.timer);
      request.reject(closedError);
    }
    pending.clear();
    setState("closed");
    events.clear();
  }

  function send(frame: string) {
    try {
      socket.send(frame);
    } catch {
      finish("Could not send a message to the host");
      socket.close();
    }
  }

  function invalidFrame() {
    finish("The host sent an invalid WebSocket message");
    socket.close(4400);
  }

  socket.addEventListener("open", () => {
    if (state === "connecting") send(JSON.stringify({ type: "auth", token }));
  });
  socket.addEventListener("close", (event) => {
    if (state === "closed") return;
    // Redialling with the same token cannot succeed, so this is not `unavailable`.
    if (event.code === 4401)
      finish("Host authentication failed", "permission_denied");
    else finish("Host connection closed");
  });
  socket.addEventListener("error", () => {
    if (state === "closed") return;
    finish("Could not connect to the WebSocket host");
    socket.close();
  });
  socket.addEventListener("message", (event) => {
    if (state === "closed") return;
    let message: unknown;
    try {
      if (typeof event.data === "string") message = JSON.parse(event.data);
    } catch {
      invalidFrame();
      return;
    }
    if (!message || typeof message !== "object") {
      invalidFrame();
      return;
    }
    if (state === "connecting") {
      if (!("type" in message) || message.type !== "ready") {
        invalidFrame();
        return;
      }
      const queued = Array.from(pending.values());
      setState("ready");
      for (const request of queued) send(request.frame);
      return;
    }
    if (
      "event" in message &&
      typeof message.event === "string" &&
      "payload" in message
    ) {
      events.emit(message.event, message.payload);
      return;
    }
    if (!("id" in message) || typeof message.id !== "number") {
      invalidFrame();
      return;
    }
    const request = pending.get(message.id);
    if (!request) return;
    if ("ok" in message && message.ok === true && "result" in message) {
      request.resolve(message.result);
    } else if ("ok" in message && message.ok === false && "error" in message) {
      request.reject(HostError.from(message.error));
    } else {
      invalidFrame();
      return;
    }
    pending.delete(message.id);
    clearTimeout(request.timer);
  });

  return {
    kind: "ws",
    get state() {
      return state;
    },
    onStateChange(handler) {
      observers.add(handler);
      return () => observers.delete(handler);
    },
    call<M extends keyof Methods>(method: M, params: Methods[M]["params"]) {
      if (state === "closed") return Promise.reject(closedError);
      const id = nextId++;
      return new Promise<Methods[M]["result"]>((resolve, reject) => {
        const frame = JSON.stringify({ id, method, params });
        const timer = setTimeout(() => {
          pending.delete(id);
          reject(new HostError("timeout", `Host request timed out: ${method}`));
        }, LONG_CALLS[method] ?? CALL_TIMEOUT);
        pending.set(id, {
          frame,
          resolve: (value) => resolve(value as Methods[M]["result"]),
          reject,
          timer,
        });
        if (state === "ready") send(frame);
      });
    },
    on: events.on,
    close() {
      if (state !== "closed") {
        finish("Host connection is closed");
        socket.close();
      }
      observers.clear();
    },
  };
}
