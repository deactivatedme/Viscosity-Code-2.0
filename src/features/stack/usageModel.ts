import type { AgentAdapterInfo } from "../../protocol/generated/AgentAdapterInfo";
import type { Provenance } from "../../protocol/generated/Provenance";
import type { ProviderAccount } from "../../protocol/generated/ProviderAccount";
import type { UsageLimit } from "../../protocol/generated/UsageLimit";
import type { UsageSummary } from "../../protocol/generated/UsageSummary";

export const unavailable = "Unavailable";
export const quantity = (value: number | null) =>
  value === null ? unavailable : value.toLocaleString("en-US");
export const usd = (value: number | null) =>
  value === null
    ? unavailable
    : `$${value.toLocaleString("en-US", { maximumFractionDigits: 9, minimumFractionDigits: 2 })}`;
export function axis(maximum: number) {
  if (!Number.isFinite(maximum) || maximum <= 0)
    return { max: 2, ticks: [0, 1, 2] };
  const half = maximum / 2;
  const unit = 10 ** Math.floor(Math.log10(half));
  const step = ([1, 2, 5, 10].find((n) => n >= half / unit) ?? 10) * unit;
  return { max: step * 2, ticks: [0, step, step * 2] };
}
export function compact(value: number) {
  return value.toLocaleString("en-US", {
    notation: "compact",
    maximumFractionDigits: 1,
  });
}

/** The owner's provenance classes, as the dashboard names them. */
export const provenanceLabel: Record<Provenance, string> = {
  reported: "officially reported",
  observed: "locally measured",
  estimated: "estimate",
};
export const provenanceText = (kind: string) =>
  provenanceLabel[kind as Provenance] ?? kind;

/** The ACP variant of a vendor's CLI shares the CLI's account and its limit reports. */
export function limitKey(adapterId: string) {
  if (adapterId === "claude-acp") return "claude-code";
  if (adapterId === "codex-acp") return "codex";
  return adapterId;
}

export type ProviderUsage = {
  key: string;
  name: string;
  sessions: number | null;
  turns: number | null;
  inputTokens: number | null;
  outputTokens: number | null;
  cacheReadTokens: number | null;
  cacheWriteTokens: number | null;
  /** Provenance labels of the token figures; empty when none were recorded. */
  provenance: string[];
  costReportedUsd: number | null;
  costEstimatedUsd: number | null;
  acus: number | null;
  /** Every integration of the provider has `usageReporting: unsupported`. */
  unsupported: boolean;
};

const providers: [string, string, string[]][] = [
  ["claude", "Claude Code", ["claude-code", "claude-acp"]],
  ["codex", "Codex", ["codex", "codex-acp"]],
  ["opencode", "OpenCode", ["opencode-acp"]],
  ["grok", "Grok Build", ["grok-acp"]],
];
const add = (a: number | null, b: number | null) =>
  a === null ? b : b === null ? a : a + b;

/**
 * One row per provider the owner named, per Devin account, per API account, and per
 * other agent with recorded usage. A metric nobody recorded stays `null`.
 */
export function providerUsage(
  summary: UsageSummary | undefined,
  adapters: readonly AgentAdapterInfo[],
  accounts: readonly ProviderAccount[],
): ProviderUsage[] {
  const rows = summary?.rows ?? [];
  const used = new Set<string>();
  const empty = (key: string, name: string): ProviderUsage => ({
    key,
    name,
    sessions: null,
    turns: null,
    inputTokens: null,
    outputTokens: null,
    cacheReadTokens: null,
    cacheWriteTokens: null,
    provenance: [],
    costReportedUsd: null,
    costEstimatedUsd: null,
    acus: null,
    unsupported: false,
  });
  const merge = (key: string, name: string, ids: string[]) => {
    const row = empty(key, name);
    const kinds = new Set<string>();
    for (const item of rows.filter((r) => ids.includes(r.adapterId))) {
      used.add(item.adapterId);
      row.sessions = add(row.sessions, item.sessions);
      row.turns = add(row.turns, item.turns);
      row.inputTokens = add(row.inputTokens, item.inputTokens);
      row.outputTokens = add(row.outputTokens, item.outputTokens);
      row.cacheReadTokens = add(row.cacheReadTokens, item.cacheReadTokens);
      row.cacheWriteTokens = add(row.cacheWriteTokens, item.cacheWriteTokens);
      row.costReportedUsd = add(row.costReportedUsd, item.costReportedUsd);
      row.costEstimatedUsd = add(row.costEstimatedUsd, item.costEstimatedUsd);
      for (const kind of item.tokenProvenance) kinds.add(provenanceText(kind));
    }
    row.provenance = [...kinds].sort();
    const known = adapters.filter(({ descriptor }) =>
      ids.includes(descriptor.id),
    );
    row.unsupported =
      known.length > 0 &&
      known.every(
        ({ descriptor }) =>
          descriptor.capabilities.manifest.usageReporting === "unsupported",
      );
    return row;
  };
  const result = providers.map(([key, name, ids]) => merge(key, name, ids));
  const devin = accounts.filter((a) => a.provider === "devin");
  for (const account of devin) {
    const cloud = summary?.cloud.find((c) => c.accountId === account.id);
    const row = empty(`devin:${account.id}`, `Devin · ${account.alias}`);
    if (cloud) {
      row.sessions = cloud.sessions;
      row.acus = cloud.acusConsumed;
      if (cloud.acusProvenance)
        row.provenance = [provenanceText(cloud.acusProvenance)];
    }
    result.push(row);
  }
  if (!devin.length) result.push(empty("devin", "Devin (cloud ACUs)"));
  for (const account of accounts.filter((a) => a.provider !== "devin")) {
    const id = `api:${account.id}`;
    result.push(merge(id, account.alias, [id]));
  }
  for (const item of rows.filter((r) => !used.has(r.adapterId)))
    result.push(merge(item.adapterId, item.adapterName, [item.adapterId]));
  return result;
}

/** What one limit report shows: its value only while it is current. */
export function limitText(limit: UsageLimit, reporter: string) {
  const observed = new Date(limit.observedAt).toLocaleString();
  if (!limit.current)
    return `${limit.window}: ${unavailable} · last reported ${observed}`;
  const used =
    limit.utilization === null
      ? unavailable
      : `${Math.round(limit.utilization * 100)}% used`;
  const resets =
    limit.resetsAt === null
      ? unavailable
      : new Date(limit.resetsAt * 1000).toLocaleString();
  const by = limit.provenance
    ? `${provenanceText(limit.provenance)} by ${reporter}`
    : `reported by ${reporter}`;
  return `${limit.window}: ${limit.status ?? unavailable} · ${used} · resets ${resets} · ${by} ${observed}`;
}
