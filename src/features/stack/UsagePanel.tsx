import { useEffect, useState } from "react";
import { Button } from "../../design/primitives/controls";
import { confirm } from "../../design/primitives/Dialog";
import { SegmentedControl } from "../../design/primitives/settingsControls";
import type { UsageSummary } from "../../protocol/generated/UsageSummary";
import type { UsageRange } from "../../protocol/generated/UsageRange";
import type { UsageDay } from "../../protocol/generated/UsageDay";
import type { UsageActive } from "../../protocol/generated/UsageActive";
import { showError } from "../../shell/toasts";
import { useStackCommand } from "./commands";
import { stackStore } from "./StackUI";
import type { StackUI } from "./StackUI";
import {
  axis,
  compact,
  limitText,
  providerUsage,
  provenanceText,
  quantity,
  usd,
  unavailable,
} from "./usageModel";
import type { ProviderUsage } from "./usageModel";
import styles from "./stack.module.css";

const colors = ["--vc-fg-0", "--vc-fg-2", "--vc-info", "--vc-ok", "--vc-warn"];
const ranges: [UsageRange, string][] = [
  ["24h", "24h"],
  ["7d", "7d"],
  ["30d", "30d"],
  ["all", "All"],
];
function history({
  days,
  names,
}: {
  days: UsageDay[];
  names: Map<string, string>;
}) {
  const adapters = [
    ...new Set(
      days.flatMap(({ perAdapter }) =>
        perAdapter.map(({ adapterId }) => adapterId),
      ),
    ),
  ].sort();
  const scale = axis(
    Math.max(
      0,
      ...days.map((day) =>
        day.perAdapter.reduce((sum, a) => sum + (a.tokens ?? 0), 0),
      ),
    ),
  );
  return {
    adapters,
    scale,
    name: (id: string) => names.get(id) ?? id,
    color: (id: string) =>
      `var(${colors[adapters.indexOf(id) % colors.length]})`,
  };
}
function Chart({
  days,
  names,
}: {
  days: UsageDay[];
  names: Map<string, string>;
}) {
  const [selected, setSelected] = useState<string>();
  const { adapters, scale, name, color } = history({ days, names });
  if (!adapters.length)
    return <p className={styles.muted}>No usage recorded yet</p>;
  const height = 110,
    left = 65,
    width = 760,
    step = (width - left - 12) / days.length;
  const tip = days.find(({ date }) => date === selected);
  return (
    <section>
      <h3>30-day token history</h3>
      <div className={styles.chart}>
        <svg viewBox={`0 0 ${width} 150`} aria-label="30-day token history">
          {scale.ticks.map((tick) => {
            const y = height + 10 - (tick / scale.max) * height;
            return (
              <g key={tick}>
                <line x1={left} x2={width - 12} y1={y} y2={y} />
                <text x={left - 8} y={y + 4} textAnchor="end">
                  {compact(tick)}
                </text>
              </g>
            );
          })}
          {days.map((day, index) => {
            const x = left + step * index;
            let offset = 0;
            return (
              <g key={day.date}>
                {day.perAdapter.length > 0 && (
                  <g
                    tabIndex={0}
                    role="img"
                    aria-label={`${day.date}: ${day.perAdapter.map((a) => `${name(a.adapterId)} ${quantity(a.tokens)} tokens, ${a.turns} turns`).join("; ")}`}
                    onFocus={() => setSelected(day.date)}
                    onBlur={() => setSelected(undefined)}
                    onMouseEnter={() => setSelected(day.date)}
                    onMouseLeave={() => setSelected(undefined)}
                  >
                    <rect
                      x={x}
                      y={10}
                      width={step - 2}
                      height={height}
                      fill="transparent"
                    />
                    {day.perAdapter.map((a) => {
                      const bar = ((a.tokens ?? 0) / scale.max) * height;
                      offset += bar;
                      return (
                        <rect
                          key={a.adapterId}
                          x={x + 1}
                          y={height + 10 - offset}
                          width={Math.max(1, step - 4)}
                          height={bar}
                          fill={color(a.adapterId)}
                        />
                      );
                    })}
                  </g>
                )}
                {index % 5 === 0 && (
                  <text x={x + step / 2} y={142} textAnchor="middle">
                    {day.date.slice(5)}
                  </text>
                )}
              </g>
            );
          })}
        </svg>
      </div>
      {tip && (
        <div className={styles.chartTip} role="tooltip">
          <strong>{tip.date}</strong>
          {tip.perAdapter.map((a) => (
            <span key={a.adapterId}>
              {name(a.adapterId)} · {quantity(a.tokens)} tokens ·{" "}
              {quantity(a.turns)} turns
            </span>
          ))}
        </div>
      )}
      <div className={styles.legend}>
        {adapters.map((id) => (
          <span key={id}>
            <i style={{ background: color(id) }} />
            {name(id)}
          </span>
        ))}
      </div>
    </section>
  );
}
const columns = [
  "Provider",
  "Sessions",
  "Turns",
  "Input",
  "Output",
  "Cache read / write",
  "Provenance",
  "Cost (reported)",
  "Cost (estimate)",
  "ACUs",
];
function Row({ row }: { row: ProviderUsage }) {
  return (
    <tr>
      <th scope="row">{row.name}</th>
      <td>{quantity(row.sessions)}</td>
      <td>{quantity(row.turns)}</td>
      <td>{quantity(row.inputTokens)}</td>
      <td>{quantity(row.outputTokens)}</td>
      <td>
        {quantity(row.cacheReadTokens)} / {quantity(row.cacheWriteTokens)}
      </td>
      <td>
        {row.provenance.length
          ? row.provenance.map((kind) => (
              <small className={styles.tag} key={kind}>
                {kind}
              </small>
            ))
          : row.unsupported
            ? "Unsupported"
            : unavailable}
      </td>
      <td>{usd(row.costReportedUsd)}</td>
      <td>{usd(row.costEstimatedUsd)}</td>
      <td>{quantity(row.acus)}</td>
    </tr>
  );
}
function totalRow(summary: UsageSummary): ProviderUsage {
  const t = summary.totals;
  const acus = summary.cloud.reduce<number | null>(
    (sum, c) =>
      c.acusConsumed === null ? sum : (sum ?? 0) + c.acusConsumed,
    null,
  );
  return {
    key: "total",
    name: "Total",
    sessions: t.sessions,
    turns: t.turns,
    inputTokens: t.inputTokens,
    outputTokens: t.outputTokens,
    cacheReadTokens: t.cacheReadTokens,
    cacheWriteTokens: t.cacheWriteTokens,
    provenance: t.tokenProvenance.map(provenanceText),
    costReportedUsd: t.costReportedUsd,
    costEstimatedUsd: t.costEstimatedUsd,
    acus,
    unsupported: false,
  };
}
/** One row per provider; a metric nobody reported reads "Unavailable", never a number. */
export function ProviderUsageTable({
  rows,
  total,
}: {
  rows: ProviderUsage[];
  total?: ProviderUsage;
}) {
  return (
    <div className={styles.tableScroll}>
      <table aria-label="Usage summary">
        <thead>
          <tr>
            {columns.map((s) => (
              <th key={s}>{s}</th>
            ))}
          </tr>
        </thead>
        <tbody>
          {rows.map((row) => (
            <Row key={row.key} row={row} />
          ))}
        </tbody>
        {total && (
          <tfoot>
            <Row row={total} />
          </tfoot>
        )}
      </table>
    </div>
  );
}
function ActiveSessionLink({
  session: s,
  ui,
}: {
  session: UsageActive["sessions"][number];
  ui: StackUI;
}) {
  const open = useStackCommand(
    "usage.open." + s.sessionId,
    "Open active session",
    () => ui.openSession(s.sessionId, s.workspaceId),
  );
  return (
    <Button size="sm" onClick={open}>
      {s.title} · {s.adapterName} · {s.model ?? unavailable} · {s.workspaceName}{" "}
      · {new Date(s.startedAt).toLocaleTimeString()}
    </Button>
  );
}
export function UsagePanel({ ui }: { ui: StackUI }) {
  const { limits, usageRevision, adapters, accounts } = stackStore();
  const [range, setRange] = useState<UsageRange>("7d");
  const [summary, setSummary] = useState<UsageSummary>();
  const [active, setActive] = useState<UsageActive["sessions"]>([]);
  const [days, setDays] = useState<UsageDay[]>([]);
  useEffect(() => {
    let live = true;
    void Promise.all([
      ui.host.call("usage.summary", { range }),
      ui.host.call("usage.daily", { days: 30 }),
    ])
      .then(([summary, { days }]) => {
        if (live) {
          setSummary(summary);
          setDays(days);
        }
      })
      .catch((error: unknown) => {
        if (live) showError(error);
      });
    return () => {
      live = false;
    };
  }, [ui, range, usageRevision]);
  useEffect(() => {
    let live = true;
    async function refresh() {
      try {
        const { sessions } = await ui.host.call("usage.activeSessions", {});
        if (live) setActive(sessions);
      } catch (error) {
        if (live) showError(error);
      }
    }
    const stop = ui.host.on("agents.sessionChanged", () => void refresh());
    void refresh();
    return () => {
      live = false;
      stop();
    };
  }, [ui]);
  const names = new Map(
    adapters.map(({ descriptor }) => [descriptor.id, descriptor.name]),
  );
  for (const a of accounts) names.set("api:" + a.id, a.alias);
  for (const row of summary?.rows ?? [])
    names.set(row.adapterId, row.adapterName);
  const clear = useStackCommand(
    "usage.clear",
    "Clear Usage Data…",
    async () => {
      if (
        (await confirm({
          title: "Clear Usage Data?",
          body: "Usage records and reported limits will be removed.",
          actions: [
            { id: "clear", label: "Clear Usage Data", variant: "primary" },
            { id: "cancel", label: "Cancel" },
          ],
          cancelId: "cancel",
        })) !== "clear"
      )
        return;
      await ui.host.call("usage.clear", { confirm: true });
      await Promise.all([ui.limits(), ui.usageChanged()]);
    },
  );
  return (
    <section className={styles.section} aria-label="Usage">
      <header>
        <h2>Usage</h2>
        <Button size="sm" onClick={clear}>
          Clear Usage Data…
        </Button>
      </header>
      <SegmentedControl<UsageRange>
        label="Usage range"
        value={range}
        choices={ranges.map(([value, label]) => ({ value, label }))}
        onChange={setRange}
      />
      <ProviderUsageTable
        rows={providerUsage(summary, adapters, accounts)}
        total={summary && totalRow(summary)}
      />
      <p className={styles.muted}>
        Sessions and turns are counted by this app (locally measured). Token and
        cost figures carry their provenance: officially reported by the
        provider&rsquo;s tool or API, locally measured, or an estimate from a
        price list. An estimate is not a charge. Unsupported: the integration
        does not report usage. Devin ACUs cover the sessions this app follows.
      </p>      {summary && (
        <p className={styles.muted}>
          {quantity(summary.totals.turnsWithoutCost)} turns without cost.
        </p>
      )}
      <Chart days={days} names={names} />
      <div className={styles.usageDetails}>
        <section>
          <h3>Active sessions</h3>
          {!active.length ? (
            <p className={styles.muted}>No active sessions</p>
          ) : (
            active.map((s) => (
              <ActiveSessionLink key={s.sessionId} session={s} ui={ui} />
            ))
          )}
        </section>
        <section>
          <h3>Reported limits</h3>
          {!limits.length ? (
            <p className={styles.muted}>No limits reported</p>
          ) : (
            <ul>
              {limits.map((limit) => (
                <li key={limit.adapterId + ":" + limit.window}>
                  {names.get(limit.adapterId) ?? limit.adapterId} ·{" "}
                  {limitText(
                    limit,
                    names.get(limit.adapterId) ?? limit.adapterId,
                  )}
                </li>
              ))}
            </ul>
          )}
        </section>
      </div>
    </section>
  );
}
