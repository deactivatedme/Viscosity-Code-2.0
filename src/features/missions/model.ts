import type { Mission } from "../../protocol/generated/Mission";
import type { MissionTask } from "../../protocol/generated/MissionTask";
import type { MissionDetails } from "../../protocol/generated/MissionDetails";
import type { MissionTaskChanged } from "../../protocol/generated/MissionTaskChanged";
import type { MissionLogChanged } from "../../protocol/generated/MissionLogChanged";
import type { MissionCompletion } from "../../protocol/generated/MissionCompletion";
import type { MissionPlanStep } from "../../protocol/generated/MissionPlanStep";
import type { MissionTaskSpec } from "../../protocol/generated/MissionTaskSpec";
import type { AuditEntry } from "../../protocol/generated/AuditEntry";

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

export function emptySpec(): MissionTaskSpec {
  return {
    assignee: null,
    scope: [],
    interfaces: [],
    acceptance: [],
    docs: [],
    completion: null,
    priority: 0,
  };
}

/** The plan step a task was made from, with all of its stated fields. */
export function taskStep(task: MissionTask): MissionPlanStep {
  const { key, title, description, dependsOn, files, spec } = task;
  return { key, title, description, dependsOn, files, spec };
}

/** Lines typed one per row, without the blank rows an editor keeps while typing. */
export function lines(text: string): string[] {
  return text.split("\n");
}

/** What is sent to the host: blank rows and an unused spec removed. */
export function cleanStep(step: MissionPlanStep): MissionPlanStep {
  const spec = { ...emptySpec(), ...step.spec };
  const filled = (values: string[]) =>
    values.map((value) => value.trim()).filter(Boolean);
  return {
    ...step,
    spec: {
      ...spec,
      scope: filled(spec.scope),
      interfaces: filled(spec.interfaces),
      acceptance: filled(spec.acceptance),
      docs: filled(spec.docs),
    },
  };
}

/** A short description of what finishes a task. */
export function completionLabel(completion: MissionCompletion | null) {
  if (!completion) return "Mission default";
  return completion.kind === "review_approval"
    ? "Review approval"
    : `\`${completion.argv.join(" ")}\` exits with 0`;
}

/** Merged tasks that neither a reviewer approved nor the user approved for merging (they
 * merged on their validation command alone), given the mission's `mission.merge` audit rows. */
export function unapprovedMerges(
  tasks: readonly MissionTask[],
  merges: readonly AuditEntry[],
): number {
  const approved = new Set(
    merges
      .filter(({ decision }) => decision === "approved")
      .map(({ detail }) => (detail as Record<string, unknown> | null)?.taskKey),
  );
  return tasks.filter(
    (task) =>
      task.status === "merged" &&
      task.review?.verdict !== "approve" &&
      !approved.has(task.key),
  ).length;
}

/** A pull request description offered for a mission's branch: its goal and what each merged
 * task reports, shown for editing before anything is sent. Validation is the recorded run. */
export function pullRequestBody(
  mission: Pick<Mission, "goal">,
  tasks: readonly MissionTask[],
): string {
  const merged = tasks.filter(({ status }) => status === "merged");
  const lines = merged.map((task) => {
    const validation = task.validation
      ? task.validation.timedOut
        ? " (validation timed out)"
        : ` (validation exit ${task.validation.exitCode ?? "Unavailable"})`
      : "";
    const summary = task.summary?.trim() ? `: ${task.summary.trim()}` : "";
    return `- ${task.title}${summary}${validation}`;
  });
  return [
    mission.goal.trim(),
    ...(lines.length ? ["", "## Tasks", ...lines] : []),
  ].join("\n");
}
