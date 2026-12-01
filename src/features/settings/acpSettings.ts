export type CustomAgent = {
  id: string;
  name: string;
  command: string;
  args: string[];
};

export const builtinAgentIds: ReadonlySet<string> = new Set([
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

// A list stored by an earlier build may use an ID that has since become a built-in agent's. Reading
// it must keep every entry so the user can rename or remove the colliding one; only writes are strict.
export function validCustomAgents(
  value: unknown,
  allowBuiltinIds = false,
): value is CustomAgent[] {
  if (!Array.isArray(value) || value.length > 20) return false;
  const ids = new Set(allowBuiltinIds ? [] : builtinAgentIds);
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
