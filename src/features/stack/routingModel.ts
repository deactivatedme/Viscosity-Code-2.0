import type { RoutingPolicy } from "../../protocol/generated/RoutingPolicy";
import type { RoutingMode } from "../../protocol/generated/RoutingMode";
import type { TaskKind } from "../../protocol/generated/TaskKind";

export const tasks: TaskKind[] = ["chat", "edit", "plan", "review"];
export const taskTitle: Record<TaskKind, string> = {
  chat: "Chat",
  edit: "Edit",
  plan: "Plan",
  review: "Review",
};
export const modeTitle: Record<RoutingMode, string> = {
  manual: "Manual",
  ordered: "Ordered",
  cost: "Cost",
  local_first: "Local first",
};
export const modeExplanation: Record<RoutingMode, string> = {
  manual: "Suggest your default agent first.",
  ordered: "Suggest agents in your preferred order.",
  cost: "Suggest non-metered agents first, followed by known prices from lowest to highest.",
  local_first:
    "Suggest local agents first, then compare metered status and known prices.",
};
export const defaultPolicy: RoutingPolicy = {
  mode: "manual",
  order: [],
  perTask: {},
  fallback: { offer: true, allowMetered: false },
  spending: { dailyUsd: null, monthlyUsd: null },
};
export function addOverride(policy: RoutingPolicy, task: TaskKind, id: string) {
  const list = policy.perTask[task] ?? [];
  if (!id || list.includes(id)) return policy;
  return { ...policy, perTask: { ...policy.perTask, [task]: [...list, id] } };
}
export function removeOverride(
  policy: RoutingPolicy,
  task: TaskKind,
  id: string,
) {
  const list = (policy.perTask[task] ?? []).filter((item) => item !== id);
  return {
    ...policy,
    perTask: { ...policy.perTask, [task]: list.length ? list : undefined },
  };
}
export function move(list: readonly string[], id: string, offset: number) {
  const result = [...list],
    i = result.indexOf(id),
    j = i + offset;
  if (i >= 0 && j >= 0 && j < result.length)
    [result[i], result[j]] = [result[j], result[i]];
  return result;
}
export function limitValue(text: string) {
  if (!text.trim()) return null;
  const value = Number(text);
  if (!Number.isFinite(value) || value < 0)
    throw Error("Enter a nonnegative USD amount.");
  return value;
}
