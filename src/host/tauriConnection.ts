import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import type { EventEnvelope } from "../protocol/generated/EventEnvelope";
import type { Methods } from "../protocol/methods";
import { eventListeners, HostError } from "./connection";
import { MAX_IN_FLIGHT, orderingKey } from "./ordering";
import type { HostConnection } from "./connection";

export function tauriConnection(): HostConnection {
  const events = eventListeners();
  let closed = false;
  let unlisten: (() => void) | undefined;
  let listenerError: HostError | undefined;
  const ready = listen<EventEnvelope>("host-event", ({ payload }) =>
    events.emit(payload.event, payload.payload),
  )
    .then((dispose) => {
      if (closed) dispose();
      else unlisten = dispose;
    })
    .catch((error: unknown) => {
      listenerError = HostError.from(error);
    });

  const tails = new Map<string, Promise<unknown>>();
  const waiting: (() => void)[] = [];
  let active = 0;
  async function admit<T>(send: () => Promise<T>): Promise<T> {
    if (active < MAX_IN_FLIGHT) active++;
    else await new Promise<void>((resume) => waiting.push(resume));
    try {
      return await send();
    } finally {
      const resume = waiting.shift();
      if (resume) resume();
      else active--;
    }
  }

  return {
    kind: "tauri",
    async call<M extends keyof Methods>(
      method: M,
      params: Methods[M]["params"],
    ): Promise<Methods[M]["result"]> {
      const key = orderingKey(method, params);
      const send = () =>
        admit(async () => {
          await ready;
          if (closed)
            throw new HostError("unavailable", "Host connection is closed");
          if (listenerError) throw listenerError;
          try {
            return await invoke<Methods[M]["result"]>("rpc", {
              method,
              params,
            });
          } catch (error) {
            throw HostError.from(error);
          }
        });
      if (key === undefined) return send();
      const previous = tails.get(key);
      const task = previous ? previous.then(send, send) : send();
      tails.set(key, task);
      try {
        return await task;
      } finally {
        if (tails.get(key) === task) tails.delete(key);
      }
    },
    on: events.on,
    close() {
      closed = true;
      unlisten?.();
      events.clear();
    },
  };
}
