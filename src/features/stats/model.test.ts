import { expect, it } from "vitest";
import type { UsageSummary } from "../../protocol/generated/UsageSummary";
import { activityLevels, statsMetrics } from "./model";

const usage: UsageSummary = {
  rows: [],
  cloud: [],
  firstRecordedAt: null,
  totalTokens: null,
  totals: {
    adapterId: "",
    adapterName: "Total",
    accountId: null,
    sessions: 0,
    turns: 1,
    inputTokens: null,
    outputTokens: null,
    cacheReadTokens: null,
    cacheWriteTokens: null,
    tokenProvenance: [],
    costReportedUsd: null,
    costEstimatedUsd: null,
    turnsWithoutCost: 1,
  },
};
it("omits unknown metrics and preserves a measured zero", () => {
  expect(statsMetrics(usage, [])?.metrics).toEqual([
    { label: "Agent turns", value: 1 },
  ]);
  expect(statsMetrics({ ...usage, totalTokens: 0 }, [], 0)?.metrics).toEqual([
    { label: "Agent turns", value: 1 },
    { label: "Sessions · this workspace", value: 0 },
    { label: "Tokens · reported by tools", value: 0 },
  ]);
  expect(
    statsMetrics({ ...usage, totals: { ...usage.totals, turns: 0 } }, []),
  ).toBeUndefined();
});
it("buckets activity into five levels", () => {
  expect(activityLevels([0, 1, 2, 3, 4])).toEqual([0, 1, 2, 3, 4]);
  expect(activityLevels([0, 0])).toEqual([0, 0]);
});
