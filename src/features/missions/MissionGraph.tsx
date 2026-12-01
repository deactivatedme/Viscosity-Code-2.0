import { useEffect, useRef, useState } from "react";
import type { CSSProperties } from "react";
import type { MissionDetails } from "../../protocol/generated/MissionDetails";
import { agentStore } from "../agents/AgentUI";
import { useMissionCommand } from "./commandButton";
import { graph, statusLabel } from "./model";
import styles from "./missions.module.css";

const width = 200,
  height = 100,
  column = 238,
  row = 121;
const active = ["implementing", "validating", "reviewing", "merging"];
function Node({
  id,
  node,
  task,
  adapter,
  selected,
  blocked,
  select,
  time,
  started,
  navigate,
}: {
  id: string;
  node: { key: string; col: number; row: number };
  task: MissionDetails["tasks"][number];
  adapter?: string;
  selected: boolean;
  blocked: boolean;
  select(): void;
  time: number;
  started?: string;
  navigate(key: string, x: number, y: number): void;
}) {
  const run = useMissionCommand(`${id}.node.${task.key}`, task.title, select);
  const needs =
    task.waitingForPermission || task.status === "awaiting_merge_approval";
  const elapsed = started
    ? Math.max(0, Math.floor((time - Date.parse(started)) / 1000))
    : undefined;
  return (
    <button
      type="button"
      className={styles.node}
      data-status={task.status}
      data-attention={needs}
      data-key={task.key}
      aria-pressed={selected}
      style={{ left: node.col * column, top: node.row * row, width, height }}
      onClick={run}
      onKeyDown={(event) => {
        const direction: Record<string, [number, number]> = {
          ArrowLeft: [-1, 0],
          ArrowRight: [1, 0],
          ArrowUp: [0, -1],
          ArrowDown: [0, 1],
        };
        const move = direction[event.key];
        if (move) {
          event.preventDefault();
          navigate(task.key, ...move);
        }
      }}
    >
      <code>{task.key}</code>
      <strong>{task.title}</strong>
      <span className={styles.nodeState} data-task-status="">
        {blocked ? "Blocked" : statusLabel(task.status)}
        {active.includes(task.status) && elapsed !== undefined
          ? ` · ${elapsed}s`
          : ""}
      </span>
      <small>
        {adapter ?? ""}
        {needs && <b>Needs you</b>}
      </small>
    </button>
  );
}

export function MissionGraph({
  data,
  selected,
  select,
  commands = data.mission.id,
}: {
  data: MissionDetails;
  selected?: string;
  select(key: string): void;
  /** Prefix of the node commands: another view showing the same mission uses its own. */
  commands?: string;
}) {
  const { columns, nodes, edges } = graph(data.tasks);
  const adapters = agentStore((state) => state.adapters);
  const surface = useRef<HTMLDivElement>(null);
  const [time, setTime] = useState(Date.now);
  const running = data.tasks.some((task) => active.includes(task.status));
  useEffect(() => {
    if (!running) return;
    const timer = window.setInterval(() => setTime(Date.now()), 1000);
    return () => window.clearInterval(timer);
  }, [running]);
  const graphWidth = Math.max(columns.length, 1) * column - 38;
  const graphHeight =
    Math.max(1, ...columns.map((items) => items?.length ?? 0)) * row - 21;
  function navigate(key: string, dx: number, dy: number) {
    const current = nodes.find((item) => item.key === key);
    if (!current) return;
    const candidates = columns[current.col + dx] ?? [];
    const next =
      candidates[
        dx ? Math.min(current.row, candidates.length - 1) : current.row + dy
      ];
    if (next)
      surface.current
        ?.querySelector<HTMLButtonElement>(`[data-key="${CSS.escape(next)}"]`)
        ?.focus();
  }
  return (
    <div className={styles.graphScroll} aria-label="Mission task graph">
      <div
        ref={surface}
        className={styles.graph}
        style={{ width: graphWidth, height: graphHeight } as CSSProperties}
      >
        <svg width={graphWidth} height={graphHeight} aria-hidden="true">
          {edges.map(({ from, to }) => {
            const a = nodes.find((n) => n.key === from),
              b = nodes.find((n) => n.key === to);
            if (!a || !b) return null;
            const ax = a.col * column + width,
              ay = a.row * row + height / 2,
              bx = b.col * column,
              by = b.row * row + height / 2,
              middle = ax + (bx - ax) / 2;
            return (
              <polyline
                key={from + "-" + to}
                data-selected={to === selected}
                points={`${ax},${ay} ${middle},${ay} ${middle},${by} ${bx},${by}`}
              />
            );
          })}
        </svg>
        {nodes.map((node) => {
          const task = data.tasks.find((item) => item.key === node.key);
          if (!task) return null;
          const adapter =
            task.spec.assignee?.adapterId ??
            (task.implementerIndex === null
              ? undefined
              : data.mission.crew.implementers[task.implementerIndex]
                  ?.adapterId);
          const started =
            data.log.findLast(
              (entry) =>
                entry.taskKey === task.key && entry.kind === task.status,
            )?.ts ??
            task.startedAt ??
            undefined;
          return (
            <Node
              key={task.key}
              id={commands}
              node={node}
              task={task}
              adapter={
                adapters.find((item) => item.descriptor.id === adapter)
                  ?.descriptor.name ?? adapter
              }
              blocked={
                task.status === "pending" &&
                task.dependsOn.some((key) =>
                  data.tasks.some(
                    (dep) =>
                      dep.key === key &&
                      [
                        "failed",
                        "conflict",
                        "cancelled",
                        "interrupted",
                      ].includes(dep.status),
                  ),
                )
              }
              selected={selected === task.key}
              select={() => select(task.key)}
              time={time}
              started={started}
              navigate={navigate}
            />
          );
        })}
      </div>
    </div>
  );
}
