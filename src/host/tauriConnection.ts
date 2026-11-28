import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import type { EventEnvelope } from "../protocol/generated/EventEnvelope";
import type { Methods } from "../protocol/methods";
import { eventListeners, HostError } from "./connection";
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

  return {
    kind: "tauri",
    async call<M extends keyof Methods>(
      method: M,
      params: Methods[M]["params"],
    ): Promise<Methods[M]["result"]> {
      await ready;
      if (closed)
        throw new HostError("unavailable", "Host connection is closed");
      if (listenerError) throw listenerError;
      try {
        return await invoke("rpc", { method, params });
      } catch (error) {
        throw HostError.from(error);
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
