import type { AgentMilestone } from "../../protocol/generated/AgentMilestone";
import type { AgentOverviewRow } from "../../protocol/generated/AgentOverviewRow";
import type { MilestoneStep } from "../../protocol/generated/MilestoneStep";
import { lifecycleLabels } from "../agents/sessionFacts";

export const UNAVAILABLE = "Unavailable";

const steps: Record<MilestoneStep, string> = {
  turn_started: "started",
  first_output: "first output",
  committed: "committed",
  validated: "validated",
  reviewed: "reviewed",
  merged: "merged",
};

/** One reached step: the validation's exit code and the review's verdict are part of it. */
export function stepText(step: AgentMilestone) {
  if (step.step === "validated")
    return step.exitCode === null
      ? "validated (no exit code)"
      : `validated (exit ${step.exitCode})`;
  if (step.step === "reviewed" && step.verdict)
    return step.verdict === "approve"
      ? "reviewed (approved)"
      : "reviewed (changes requested)";
  return steps[step.step];
}

/** A step's name whether or not it was reached. */
export function stepName(step: AgentMilestone) {
  return step.reached ? stepText(step) : steps[step.step];
}

/**
 * The steps reached out of the steps this agent's pipeline has, for example
 * "3 of 5 steps: started, first output, committed". No pipeline, no text: the state is all
 * there is. Nothing here is a percentage.
 */
export function milestoneText(row: Pick<AgentOverviewRow, "milestones">) {
  if (!row.milestones) return undefined;
  const reached = row.milestones.filter((step) => step.reached);
  const count = `${reached.length} of ${row.milestones.length} steps`;
  return reached.length
    ? `${count}: ${reached.map(stepText).join(", ")}`
    : count;
}

export function stateText(
  row: Pick<AgentOverviewRow, "lifecycle" | "statusDetail">,
) {
  if (row.lifecycle) return lifecycleLabels[row.lifecycle];
  return row.statusDetail ?? UNAVAILABLE;
}

const active = new Set(["connecting", "running", "waiting_for_approval"]);
export function isActive(row: Pick<AgentOverviewRow, "lifecycle">) {
  return !!row.lifecycle && active.has(row.lifecycle);
}

export function duration(ms: number) {
  const seconds = Math.max(0, Math.floor(ms / 1000));
  const hours = Math.floor(seconds / 3600);
  const minutes = Math.floor((seconds % 3600) / 60);
  const rest = seconds % 60;
  return hours
    ? `${hours}h ${minutes}m`
    : minutes
      ? `${minutes}m ${rest}s`
      : `${rest}s`;
}

/** Time since the current turn started; for a finished turn, how long it took. */
export function elapsedText(
  row: Pick<AgentOverviewRow, "turnStartedAt" | "turnEndedAt" | "lifecycle">,
  now: number,
) {
  const start = row.turnStartedAt ? Date.parse(row.turnStartedAt) : NaN;
  if (Number.isNaN(start)) return UNAVAILABLE;
  if (isActive(row)) return duration(now - start);
  const end = row.turnEndedAt ? Date.parse(row.turnEndedAt) : NaN;
  return Number.isNaN(end) ? UNAVAILABLE : `took ${duration(end - start)}`;
}

export function filesText(row: Pick<AgentOverviewRow, "files">) {
  if (!row.files) return UNAVAILABLE;
  const count = row.files.files.length;
  const more = row.files.truncated ? "+" : "";
  return count === 1 && !more ? "1 file" : `${count}${more} files`;
}

function tokens(value: number) {
  return value.toLocaleString(undefined, { notation: "compact" });
}

export function usageText(row: Pick<AgentOverviewRow, "usage">) {
  const usage = row.usage;
  if (!usage) return UNAVAILABLE;
  const parts: string[] = [];
  if (usage.inputTokens !== null) parts.push(`${tokens(usage.inputTokens)} in`);
  if (usage.outputTokens !== null)
    parts.push(`${tokens(usage.outputTokens)} out`);
  if (usage.costUsd !== null) {
    const kind =
      usage.costProvenance && usage.costProvenance !== "reported"
        ? ` (${usage.costProvenance})`
        : "";
    parts.push(`$${usage.costUsd.toFixed(2)}${kind}`);
  }
  if (usage.acus !== null) parts.push(`${usage.acus} ACUs`);
  return parts.length ? parts.join(" · ") : UNAVAILABLE;
}

export function agentText(
  row: Pick<AgentOverviewRow, "adapterName" | "adapterId" | "model">,
) {
  return `${row.adapterName ?? row.adapterId} · ${row.model ?? `model ${UNAVAILABLE}`}`;
}

export type Line =
  | { id: string; heading: string; missionId?: string }
  | { id: string; row: AgentOverviewRow };

/**
 * The table's lines: each mission's agents under its title, then the agents that belong to
 * no mission. Within a group the host's order (newest first) is kept.
 */
export function lines(rows: readonly AgentOverviewRow[]): Line[] {
  const missions = new Map<string, AgentOverviewRow[]>();
  const others: AgentOverviewRow[] = [];
  for (const row of rows) {
    if (row.missionId) {
      const group = missions.get(row.missionId) ?? [];
      group.push(row);
      missions.set(row.missionId, group);
    } else others.push(row);
  }
  const result: Line[] = [];
  for (const [missionId, group] of missions) {
    const status = group[0].missionStatus?.replaceAll("_", " ");
    result.push({
      id: `mission:${missionId}`,
      heading: `Mission · ${group[0].missionTitle ?? missionId}${status ? ` · ${status}` : ""}`,
      missionId,
    });
    for (const row of group) result.push({ id: row.id, row });
  }
  if (others.length && missions.size)
    result.push({ id: "others", heading: "Other agents" });
  for (const row of others) result.push({ id: row.id, row });
  return result;
}

/**
 * Applies a page of rows. `asked` are the ids that were requested: those the host no longer
 * returns are gone. One row per agent is kept; nothing else accumulates.
 */
export function merge(
  rows: readonly AgentOverviewRow[],
  page: readonly AgentOverviewRow[],
  asked?: readonly string[],
) {
  const fresh = new Map(page.map((row) => [row.id, row]));
  const gone = new Set(asked?.filter((id) => !fresh.has(id)));
  const kept = rows
    .filter((row) => !gone.has(row.id))
    .map((row) => {
      const next = fresh.get(row.id);
      fresh.delete(row.id);
      return next ?? row;
    });
  const added = [...fresh.values()];
  // An agent that appears between pages is the newest: it goes first, as the host orders.
  return asked ? [...added, ...kept] : [...kept, ...added];
}
