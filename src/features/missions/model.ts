import type { MissionTask } from "../../protocol/generated/MissionTask";
import type { MissionDetails } from "../../protocol/generated/MissionDetails";
import type { MissionTaskChanged } from "../../protocol/generated/MissionTaskChanged";
import type { MissionLogChanged } from "../../protocol/generated/MissionLogChanged";

export function words(input: string): string[] {
  const result: string[] = [];
  let token = "";
  let started = false;
  let quote: "'" | '"' | undefined;
  for (let i = 0; i < input.length; i++) {
    const c = input[i];
    if (c === "\0") throw new Error("The command contains a NUL character");
    if (c === quote) {
      quote = undefined;
      continue;
    }
    if (!quote && (c === "'" || c === '"')) {
      quote = c;
      started = true;
      continue;
    }
    if (!quote && /[ \t\n\r]/.test(c)) {
      if (started) result.push(token);
      token = "";
      started = false;
      continue;
    }
    if (c === "\\" && quote !== "'") {
      const next = input[i + 1];
      if (next === undefined) throw new Error("Trailing backslash in command");
      if (next === "\n") {
        i++;
        continue;
      }
      if (!quote || ['"', "\\", "$", "`"].includes(next)) {
        token += next;
        started = true;
        i++;
        continue;
      }
    }
    started = true;
    token += c;
  }
  if (quote) throw new Error("Unbalanced quotes in command");
  if (started) result.push(token);
  if (result.length && !result[0].trim())
    throw new Error("Enter a command name");
  return result;
}

type TaskInput = Pick<MissionTask, "key" | "dependsOn">;
export function graph(tasks: readonly TaskInput[]) {
  const byKey = new Map(tasks.map((task) => [task.key, task]));
  const depths = new Map<string, number>();
  const visiting = new Set<string>();
  function depth(key: string): number {
    const known = depths.get(key);
    if (known !== undefined) return known;
    const task = byKey.get(key);
    if (!task || visiting.has(key)) return 0;
    visiting.add(key);
    const value = task.dependsOn.reduce(
      (max, dep) => Math.max(max, depth(dep) + 1),
      0,
    );
    visiting.delete(key);
    depths.set(key, value);
    return value;
  }
  const columns: string[][] = [];
  const nodes = tasks.map(({ key }) => {
    const col = depth(key);
    const list = columns[col] ?? (columns[col] = []);
    const row = list.length;
    list.push(key);
    return { key, col, row };
  });
  const edges = tasks.flatMap(({ key, dependsOn }) =>
    dependsOn
      .filter((dep) => byKey.has(dep))
      .map((dep) => ({ from: dep, to: key })),
  );
  return { columns, nodes, edges };
}

export function taskEvent(
  data: MissionDetails,
  { task }: MissionTaskChanged,
): MissionDetails {
  return {
    ...data,
    tasks: [
      ...data.tasks.filter((candidate) => candidate.key !== task.key),
      task,
    ].sort((first, second) => first.position - second.position),
  };
}

export function logEvent(
  data: MissionDetails,
  { entry }: MissionLogChanged,
): MissionDetails {
  if (data.log.some(({ seq }) => seq === entry.seq)) return data;
  return {
    ...data,
    log: [...data.log, entry].sort((a, b) => a.seq - b.seq).slice(-200),
  };
}

export function statusLabel(status: string) {
  const value = status.replaceAll("_", " ");
  return value[0]?.toUpperCase() + value.slice(1);
}

export function relativeTime(timestamp: string) {
  const minutes = Math.max(
    0,
    Math.floor((Date.now() - Date.parse(timestamp)) / 60_000),
  );
  if (minutes < 1) return "just now";
  if (minutes < 60) return `${minutes}m ago`;
  if (minutes < 1440) return `${Math.floor(minutes / 60)}h ago`;
  return `${Math.floor(minutes / 1440)}d ago`;
}
