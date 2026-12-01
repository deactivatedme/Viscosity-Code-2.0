// @vitest-environment jsdom
import { cleanup, render, screen, within } from "@testing-library/react";
import { afterEach, expect, test } from "vitest";
import type { AgentAdapterInfo } from "../../protocol/generated/AgentAdapterInfo";
import type { CapabilityManifest } from "../../protocol/generated/CapabilityManifest";
import type { ProviderAccount } from "../../protocol/generated/ProviderAccount";
import type { UsageLimit } from "../../protocol/generated/UsageLimit";
import type { UsageRow } from "../../protocol/generated/UsageRow";
import type { UsageSummary } from "../../protocol/generated/UsageSummary";
import { capabilityLabels } from "../agents/sessionFacts";
import { ProviderUsageTable } from "./UsagePanel";
import { limitText, providerUsage } from "./usageModel";

afterEach(cleanup);

function adapter(id: string, usage: "supported" | "unsupported") {
  const manifest = Object.fromEntries(
    Object.keys(capabilityLabels).map((key) => [key, "supported"]),
  ) as CapabilityManifest;
  manifest.usageReporting = usage;
  return {
    descriptor: {
      id,
      name: id,
      kind: "acp",
      permissionModes: [],
      defaultMode: "",
      modelSuggestions: [],
      capabilities: {
        streaming: true,
        resume: false,
        permissionPrompts: false,
        modelSelection: false,
        personaInjection: "none",
        manifest,
      },
    },
    status: {
      installed: true,
      executablePath: null,
      version: null,
      auth: { state: "unknown", method: null, plan: null },
      problems: [],
      installHint: null,
    },
  } satisfies AgentAdapterInfo;
}
function row(adapterId: string, values: Partial<UsageRow>): UsageRow {
  return {
    adapterId,
    adapterName: adapterId,
    accountId: null,
    sessions: 1,
    turns: 1,
    inputTokens: null,
    outputTokens: null,
    cacheReadTokens: null,
    cacheWriteTokens: null,
    tokenProvenance: [],
    costReportedUsd: null,
    costEstimatedUsd: null,
    turnsWithoutCost: 1,
    ...values,
  };
}
const account = (id: string, provider: string, alias: string) =>
  ({
    id,
    provider,
    alias,
    authMethod: "api_key",
    envVar: null,
    baseUrl: "https://example.invalid",
    metered: true,
    enabled: true,
    priority: 0,
    status: null,
    createdAt: "",
    updatedAt: "",
    allowPlainHttp: false,
    hasSecret: true,
    orgId: null,
  }) satisfies ProviderAccount;

test("every named provider gets a row and one with no usage data shows Unavailable, never a number", () => {
  const summary: UsageSummary = {
    rows: [
      row("claude-code", {
        inputTokens: 7,
        outputTokens: 5,
        tokenProvenance: ["reported"],
        costEstimatedUsd: 0.004,
      }),
      row("claude-acp", { sessions: 2, turns: 3, inputTokens: 1 }),
      row("cursor-acp", {}),
    ],
    totals: row("", { adapterName: "Total" }),
    firstRecordedAt: null,
    totalTokens: 13,
    cloud: [
      {
        provider: "devin",
        accountId: "d1",
        accountName: "Team Devin",
        sessions: 2,
        acusConsumed: 2.5,
        acusProvenance: "reported",
      },
    ],
  };
  const rows = providerUsage(
    summary,
    [
      adapter("opencode-acp", "supported"),
      adapter("cursor-acp", "unsupported"),
    ],
    [account("d1", "devin", "Team Devin"), account("a1", "openai", "Team API")],
  );
  expect(rows.map((r) => r.name)).toEqual([
    "Claude Code",
    "Codex",
    "OpenCode",
    "Grok Build",
    "Devin · Team Devin",
    "Team API",
    "cursor-acp",
  ]);
  const claude = rows[0];
  expect([claude.sessions, claude.turns, claude.inputTokens]).toEqual([
    3, 4, 8,
  ]);
  expect(claude.provenance).toEqual(["officially reported"]);
  expect(claude.costReportedUsd).toBeNull();
  expect(claude.costEstimatedUsd).toBe(0.004);

  render(<ProviderUsageTable rows={rows} />);
  const table = screen.getByRole("table", { name: "Usage summary" });
  for (const name of ["OpenCode", "Grok Build", "Codex", "Team API"]) {
    const cells = within(table)
      .getByRole("row", { name: new RegExp(`^${name}`) })
      .querySelectorAll("td");
    expect(cells.length).toBe(9);
    for (const cell of cells) {
      expect(cell.textContent).toContain("Unavailable");
      expect(cell.textContent).not.toMatch(/\d/);
    }
  }
  const devin = within(table).getByRole("row", { name: /^Devin · Team Devin/ });
  expect(devin.textContent).toContain("2.5");
  expect(devin.textContent).toContain("officially reported");
  const cursor = within(table).getByRole("row", { name: /^cursor-acp/ });
  expect(cursor.textContent).toContain("Unsupported");
});

test("a limit report shows its value only while it is current", () => {
  const limit: UsageLimit = {
    adapterId: "codex",
    window: "primary (5h)",
    status: null,
    resetsAt: Date.now() / 1000 + 3600,
    utilization: 0.42,
    observedAt: "2026-12-01T10:00:00Z",
    provenance: "reported",
    current: true,
  };
  expect(limitText(limit, "Codex")).toContain("42% used");
  expect(limitText(limit, "Codex")).toContain("officially reported by Codex");
  const stale = limitText({ ...limit, current: false }, "Codex");
  expect(stale).toMatch(/^primary \(5h\): Unavailable · last reported /);
  expect(stale).not.toContain("42");
});
