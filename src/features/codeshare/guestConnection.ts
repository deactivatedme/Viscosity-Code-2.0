// The guest's view of a Codeshare host. Requests go to the host through the guest's own
// loopback proxy, except state that belongs to the guest's own machine: settings stay
// with the guest's local host, and the guest's window layout and recovery buffers are
// not stored on the host (shared edits live in the host's shared documents).
import type { HostConnection } from "../../host/connection";
import type { WsConnection } from "../../host/wsConnection";
import type { Events, Methods } from "../../protocol/methods";

const LOCAL = new Set<keyof Methods>([
  "settings.getAll",
  "settings.set",
  "settings.remove",
]);

// Document sync for the host's language servers comes from the owner's editor, which holds
// the same shared text; a guest's editor only queries them.
const NOT_STORED: Partial<Record<keyof Methods, unknown>> = {
  "lsp.open": {},
  "lsp.change": {},
  "lsp.save": {},
  "lsp.close": {},
  "recovery.list": { entries: [] },
  "recovery.get": { entry: null },
  "recovery.put": {},
  "recovery.delete": {},
  "workspace.saveState": {},
};

export function guestConnection(
  proxy: WsConnection,
  local: HostConnection,
): WsConnection {
  return {
    kind: "ws",
    get state() {
      return proxy.state;
    },
    onStateChange: (handler) => proxy.onStateChange(handler),
    call<M extends keyof Methods>(
      method: M,
      params: Methods[M]["params"],
    ): Promise<Methods[M]["result"]> {
      if (LOCAL.has(method)) return local.call(method, params);
      if (method in NOT_STORED)
        return Promise.resolve(NOT_STORED[method] as Methods[M]["result"]);
      return proxy.call(method, params);
    },
    on<E extends keyof Events>(
      event: E,
      handler: (payload: Events[E]) => void,
    ) {
      return event === "settings.changed"
        ? local.on(event, handler)
        : proxy.on(event, handler);
    },
    close: () => proxy.close(),
  };
}
