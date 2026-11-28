import type { AgentAdapterInfo } from "../../protocol/generated/AgentAdapterInfo";

const variants: Record<string, string> = {
  "claude-code": "claude-acp",
  codex: "codex-acp",
};

export function toolName(id: string, name: string) {
  if (id === "claude-code" || id === "claude-acp") return "Claude Code";
  if (id === "codex" || id === "codex-acp") return "Codex";
  return name;
}

export function defaultAdapter(
  adapters: readonly AgentAdapterInfo[],
  preferred: string,
  preferAcp: boolean,
  explicit?: string,
) {
  const find = (id: string, installed = true) =>
    adapters.find(
      (item) =>
        item.descriptor.id === id && (!installed || item.status.installed),
    );
  if (explicit) return find(explicit, false);
  const id = preferred || "claude-code";
  return (
    (preferAcp && variants[id] ? find(variants[id]) : undefined) ??
    find(id) ??
    adapters.find((item) => item.status.installed) ??
    find(id, false) ??
    adapters[0]
  );
}

export function arenaDefaults(
  adapters: readonly AgentAdapterInfo[],
  preferred: string,
  preferAcp: boolean,
) {
  const first = defaultAdapter(adapters, preferred, preferAcp);
  if (!first) return [];
  const family = toolName(first.descriptor.id, first.descriptor.name);
  const other = adapters.filter(
    (item) => toolName(item.descriptor.id, item.descriptor.name) !== family,
  );
  const second = defaultAdapter(
    other,
    family === "Codex" ? "claude-code" : "codex",
    preferAcp,
  );
  const ordered = [first, ...(second ? [second] : [])];
  return [...ordered, ...adapters.filter((item) => !ordered.includes(item))];
}
