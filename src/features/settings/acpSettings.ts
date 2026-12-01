export type CustomAgent = {
  id: string;
  name: string;
  command: string;
  args: string[];
};

export function validCustomAgents(value: unknown): value is CustomAgent[] {
  if (!Array.isArray(value) || value.length > 20) return false;
  const ids = new Set([
    "claude-code",
    "codex",
    "devin-acp",
    "claude-acp",
    "codex-acp",
    "cursor-acp",
    "antigravity-acp",
    "opencode-acp",
    "grok-acp",
  ]);
  for (const item of value as unknown[]) {
    if (
      !item ||
      typeof item !== "object" ||
      !("id" in item) ||
      typeof item.id !== "string" ||
      !/^[a-z0-9-]{1,32}$/.test(item.id) ||
      ids.has(item.id) ||
      !("name" in item) ||
      typeof item.name !== "string" ||
      !item.name.trim() ||
      !("command" in item) ||
      typeof item.command !== "string" ||
      !item.command.trim() ||
      !("args" in item) ||
      !Array.isArray(item.args) ||
      !item.args.every((arg: unknown) => typeof arg === "string")
    )
      return false;
    ids.add(item.id);
  }
  return true;
}
