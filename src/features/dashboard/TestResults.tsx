import { useState } from "react";
import { VirtualList } from "../../design/primitives/VirtualList";
import type { AgentOverviewRow } from "../../protocol/generated/AgentOverviewRow";
import { useAction } from "../../shell/useAction";
import { agentText, duration } from "./model";
import styles from "./dashboard.module.css";

/** A recorded validation run: mission tasks' and arena contestants' commands, newest agent first. */
export function testResults(rows: readonly AgentOverviewRow[]) {
  return rows.filter(
    (
      row,
    ): row is AgentOverviewRow & {
      validation: NonNullable<AgentOverviewRow["validation"]>;
    } => !!row.validation,
  );
}

function Result({
  row,
  index,
  active,
  select,
}: {
  row: ReturnType<typeof testResults>[number];
  index: number;
  active: boolean;
  select(): void;
}) {
  const open = useAction(
    `dashboard.test:${row.id}`,
    "Show the Agent of This Test Result",
    "Agents Dashboard",
    select,
  );
  const run = row.validation;
  const exit = run.timedOut
    ? "timed out"
    : run.exitCode === null
      ? "exit code Unavailable"
      : `exit ${run.exitCode}`;
  return (
    <button
      type="button"
      role="treeitem"
      id={`dashboard-test-${index}`}
      aria-selected={active}
      tabIndex={-1}
      className={styles.result}
      data-failed={run.timedOut || run.exitCode !== 0 || undefined}
      onClick={open}
      title={run.outputTail}
    >
      <code>{run.command.join(" ")}</code>
      <span>{exit}</span>
      <span>{duration(run.durationMs)}</span>
      <span>
        {row.taskKey ? `${row.taskKey} · ` : ""}
        {agentText(row)}
      </span>
      <span className={styles.tail}>
        {run.outputTail.trim().split("\n").at(-1) ?? ""}
      </span>
    </button>
  );
}

export function TestResults({
  rows,
  select,
}: {
  rows: readonly AgentOverviewRow[];
  select(id: string): void;
}) {
  const results = testResults(rows);
  const [active, setActive] = useState(-1);
  if (!results.length)
    return (
      <p className={styles.empty}>
        No validation results recorded for the agents shown.
      </p>
    );
  return (
    <VirtualList
      items={results}
      active={active}
      label="Test results"
      itemId={(index) => `dashboard-test-${index}`}
      onKeyDown={(event) => {
        const step =
          event.key === "ArrowDown" ? 1 : event.key === "ArrowUp" ? -1 : 0;
        if (event.key === "Enter" && results[active]) {
          event.preventDefault();
          select(results[active].id);
        }
        if (!step) return;
        event.preventDefault();
        setActive((index) =>
          Math.min(results.length - 1, Math.max(0, index + step)),
        );
      }}
      render={(row, index) => (
        <Result
          row={row}
          index={index}
          active={index === active}
          select={() => select(row.id)}
        />
      )}
    />
  );
}
