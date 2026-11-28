import { invoke } from "@tauri-apps/api/core";
import type { HostConnection } from "../../host/connection";

export async function openWebUrl(host: HostConnection, url: string) {
  const target = URL.parse(url);
  if (!target || !["http:", "https:"].includes(target.protocol))
    throw new Error("Only HTTP and HTTPS links can be opened.");
  if (host.kind === "tauri")
    await invoke("plugin:opener|open_url", { url: target.href });
  else window.open(target.href, "_blank", "noopener,noreferrer");
}
