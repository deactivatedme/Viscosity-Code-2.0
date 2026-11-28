import type { HostConnection } from "./connection";
import { HostError } from "./connection";
import { tauriConnection } from "./tauriConnection";
import { wsConnection } from "./wsConnection";

const HOST_KEY = "viscosity.host";
const TOKEN_KEY = "viscosity.token";

export function connect(): HostConnection | null {
  if ("__TAURI_INTERNALS__" in window) return tauriConnection();

  const hash = new URLSearchParams(window.location.hash.slice(1));
  const hasHostFragment = hash.has("host") || hash.has("token");
  if (hasHostFragment) {
    window.history.replaceState(
      null,
      "",
      window.location.pathname + window.location.search,
    );
    sessionStorage.removeItem(HOST_KEY);
    sessionStorage.removeItem(TOKEN_KEY);
  }
  const host = hasHostFragment
    ? hash.get("host")
    : sessionStorage.getItem(HOST_KEY);
  const token = hasHostFragment
    ? hash.get("token")
    : sessionStorage.getItem(TOKEN_KEY);
  if (!host || !token) return null;

  const url = URL.parse(host);
  if (
    !url ||
    url.protocol !== "ws:" ||
    !["127.0.0.1", "localhost"].includes(url.hostname) ||
    url.pathname !== "/rpc" ||
    url.username ||
    url.password ||
    url.search ||
    url.hash
  ) {
    throw new HostError(
      "invalid_params",
      "Host URL must point to a local WebSocket at /rpc",
    );
  }
  sessionStorage.setItem(HOST_KEY, url.href);
  sessionStorage.setItem(TOKEN_KEY, token);
  return wsConnection(url.href, token);
}
