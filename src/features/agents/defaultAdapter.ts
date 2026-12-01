import type { AgentAdapterInfo } from "../../protocol/generated/AgentAdapterInfo";
import { resolveAdapterId, visibleAdapters } from "./catalog";

export function toolName(id: string, name: string) {
  if (id === "claude-code" || id === "claude-acp") return "Claude Code";
  if (id === "codex" || id === "codex-acp") return "Codex";
  return name;
}

/**
 * The adapter for a new chat. ACP-first: a stored CLI preference resolves to the
 * ACP counterpart, and CLI integrations are never chosen unless they are enabled.
 */
export function defaultAdapter(
  adapters: readonly AgentAdapterInfo[],
  preferred: string,
  showCli: boolean,
  explicit?: string,
) {
  const pool = visibleAdapters(adapters, showCli);
  const find = (id: string, installed = true) =>
    pool.find(
      (item) =>
        item.descriptor.id === id && (!installed || item.status.installed),
    );
  if (explicit) return adapters.find((item) => item.descriptor.id === explicit);
  const id = resolveAdapterId(preferred || "claude-acp", showCli);
  // Cursor is optional: it is used when the user chose it, never as a fallback.
  const fallback = pool.filter((item) => item.descriptor.id !== "cursor-acp");
  return (
    find(id) ??
    fallback.find((item) => item.status.installed) ??
    find(id, false) ??
    fallback[0]
  );
}

export function arenaDefaults(
  adapters: readonly AgentAdapterInfo[],
  preferred: string,
  showCli: boolean,
) {
  const pool = visibleAdapters(adapters, showCli);
  const first = defaultAdapter(pool, preferred, showCli);
  if (!first) return [];
  const family = toolName(first.descriptor.id, first.descriptor.name);
  const other = pool.filter(
    (item) => toolName(item.descriptor.id, item.descriptor.name) !== family,
  );
  const second = defaultAdapter(
    other,
    family === "Codex" ? "claude-acp" : "codex-acp",
    showCli,
  );
  const ordered = [first, ...(second ? [second] : [])];
  return [...ordered, ...pool.filter((item) => !ordered.includes(item))];
}
