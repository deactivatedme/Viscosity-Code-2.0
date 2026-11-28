import type { UsageSummary } from "../../protocol/generated/UsageSummary";
import type { UsageDay } from "../../protocol/generated/UsageDay";
import type { Mission } from "../../protocol/generated/Mission";

export function statsMetrics(
  summary: UsageSummary,
  days: UsageDay[],
  sessions?: number,
  missions?: Mission[],
) {
  if (!summary.totals.turns) return undefined;
  const totals = summary.totals;
  const first = summary.firstRecordedAt
    ? new Date(summary.firstRecordedAt).toLocaleDateString("en-CA")
    : days.find(({ perAdapter }) => perAdapter.length)?.date;
  const metrics = [{ label: "Agent turns", value: totals.turns }];
  if (sessions !== undefined)
    metrics.push({ label: "Sessions · this workspace", value: sessions });
  if (missions) {
    metrics.push({
      label: "Missions completed · this workspace",
      value: missions.filter(({ status }) => status === "completed").length,
    });
    metrics.push({
      label: "Tasks merged · this workspace",
      value: missions.reduce((sum, { merged }) => sum + merged, 0),
    });
  }
  if (summary.totalTokens !== null && summary.totalTokens !== undefined)
    metrics.push({
      label: "Tokens · reported by tools",
      value: summary.totalTokens,
    });
  return {
    first,
    today: days.at(-1)?.date,
    metrics,
    top: [...summary.rows].sort(
      (a, b) => b.turns - a.turns || a.adapterName.localeCompare(b.adapterName),
    )[0]?.adapterName,
  };
}

export function activityLevels(turns: readonly number[]) {
  const maximum = Math.max(0, ...turns);
  return turns.map((count) =>
    count > 0 ? Math.min(4, Math.ceil((count * 4) / maximum)) : 0,
  );
}
