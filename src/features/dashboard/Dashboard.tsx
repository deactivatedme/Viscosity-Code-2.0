import { useEffect, useMemo, useRef, useState } from "react";
import type { KeyboardEvent } from "react";
import { Button } from "../../design/primitives/controls";
import { VirtualList } from "../../design/primitives/VirtualList";
import type { AgentOverviewRow } from "../../protocol/generated/AgentOverviewRow";
import { runCommand } from "../../shell/commands";
import { showError } from "../../shell/toasts";
import { useAction } from "../../shell/useAction";
import { Timeline } from "../timeline/Timeline";
import {
  latestWorkspaceState,
  objectState,
  updateWorkspaceState,
} from "../workspace/workspaceState";
import { AgentDetail } from "./AgentDetail";
import { type Context, registerDashboardCommands } from "./actions";
import { DashboardData, dashboardStore } from "./DashboardData";
import {
  agentText,
  elapsedText,
  filesText,
  isActive,
  lines,
  milestoneText,
  stateText,
  UNAVAILABLE,
  usageText,
} from "./model";
import { TestResults } from "./TestResults";
import styles from "./dashboard.module.css";

type Sizes = { detailWidth: number; bottomHeight: number };
const DEFAULT: Sizes = { detailWidth: 380, bottomHeight: 240 };
const LIMITS = { detailWidth: [240, 900], bottomHeight: [120, 700] } as const;

function clamp(key: keyof Sizes, value: number) {
  const [min, max] = LIMITS[key];
  return Math.min(max, Math.max(min, Math.round(value)));
}

/** The sizes this workspace saved, or the defaults. */
function savedSizes(context: Context): Sizes {
  const { editor } = context;
  const state = objectState(
    latestWorkspaceState(editor.connection, editor.workspace.id) ??
      editor.workspace.state,
  );
  const saved = objectState(state.dashboard ?? null);
  const read = (key: keyof Sizes) =>
    typeof saved[key] === "number" ? clamp(key, saved[key]) : DEFAULT[key];
  return {
    detailWidth: read("detailWidth"),
    bottomHeight: read("bottomHeight"),
  };
}

function Splitter({
  label,
  vertical,
  value,
  min,
  max,
  change,
}: {
  label: string;
  vertical: boolean;
  value: number;
  min: number;
  max: number;
  change(value: number): void;
}) {
  const drag = useRef<{ start: number; value: number } | undefined>(undefined);
  // The detail panel is on the right and the bottom panel below: dragging towards them shrinks them.
  const position = (event: { clientX: number; clientY: number }) =>
    vertical ? event.clientX : event.clientY;
  return (
    <div
      role="separator"
      aria-label={label}
      aria-orientation={vertical ? "vertical" : "horizontal"}
      aria-valuemin={min}
      aria-valuemax={max}
      aria-valuenow={value}
      tabIndex={0}
      className={vertical ? styles.splitVertical : styles.splitHorizontal}
      onKeyDown={(event) => {
        const keys = vertical
          ? { ArrowLeft: 10, ArrowRight: -10 }
          : { ArrowUp: 10, ArrowDown: -10 };
        const step = keys[event.key as keyof typeof keys];
        if (!step) return;
        event.preventDefault();
        change(value + step);
      }}
      onPointerDown={(event) => {
        drag.current = { start: position(event), value };
        event.currentTarget.setPointerCapture(event.pointerId);
      }}
      onPointerMove={(event) => {
        if (drag.current)
          change(drag.current.value + drag.current.start - position(event));
      }}
      onLostPointerCapture={() => {
        drag.current = undefined;
      }}
    />
  );
}

function Row({
  row,
  index,
  selected,
  now,
  select,
}: {
  row: AgentOverviewRow;
  index: number;
  selected: boolean;
  now: number;
  select(): void;
}) {
  const action = useAction(
    `dashboard.select:${row.id}`,
    "Select Agent",
    "Agents Dashboard",
    select,
  );
  const progress = milestoneText(row);
  const last = row.actions[0];
  const cells: [string, string][] = [
    ["Agent", agentText(row)],
    ["Task", row.task ?? UNAVAILABLE],
    [
      "Environment",
      [row.environment ?? UNAVAILABLE, row.worktree ?? row.cwd]
        .filter(Boolean)
        .join(" · "),
    ],
    ["State", stateText(row)],
    ["Progress", progress ?? stateText(row)],
    ["Last action", last ? last.title : "None recorded"],
    ["Files changed", filesText(row)],
    ["Elapsed", elapsedText(row, now)],
    ["Last error", row.lastError ?? "None"],
    ["Usage", usageText(row)],
  ];
  return (
    <button
      type="button"
      role="treeitem"
      id={`dashboard-row-${index}`}
      aria-selected={selected}
      aria-label={`${agentText(row)}: ${row.task ?? "task unavailable"}`}
      tabIndex={-1}
      className={styles.row}
      data-lifecycle={row.lifecycle ?? undefined}
      data-error={!!row.lastError || undefined}
      onClick={action}
      onDoubleClick={() => void runCommand("dashboard.openAgent")}
    >
      {cells.map(([name, text]) => (
        <span key={name} title={`${name}: ${text}`} data-column={name}>
          {text}
        </span>
      ))}
    </button>
  );
}

export function Dashboard(context: Context) {
  const { editor, agents, missions } = context;
  const host = editor.connection;
  const [data, setData] = useState<DashboardData>();
  const rows = dashboardStore((state) => state.rows);
  const hasMore = dashboardStore((state) => state.hasMore);
  const loaded = dashboardStore((state) => state.loaded);
  const selected = dashboardStore((state) => state.selected);
  const [sizes, setSizes] = useState(() => savedSizes(context));
  const [panel, setPanel] = useState<"activity" | "tests">("activity");
  const [now, setNow] = useState(Date.now);
  const items = useMemo(() => lines(rows), [rows]);
  const active = items.findIndex((line) => line.id === selected);
  const running = rows.some(isActive);

  useEffect(() => {
    const next = new DashboardData(host);
    setData(next);
    void next.load().catch(showError);
    return () => next.dispose();
  }, [host]);
  useEffect(
    () => registerDashboardCommands({ editor, agents, missions }),
    [editor, agents, missions],
  );
  useEffect(() => {
    if (!running) return;
    const timer = window.setInterval(() => setNow(Date.now()), 1000);
    return () => window.clearInterval(timer);
  }, [running]);

  const more = useAction(
    "dashboard.more",
    "Load More Agents",
    "Agents Dashboard",
    async () => {
      await data?.more();
    },
  );
  const showActivity = useAction(
    "dashboard.showActivity",
    "Show Activity of All Agents",
    "Agents Dashboard",
    () => setPanel("activity"),
  );
  const showTests = useAction(
    "dashboard.showTestResults",
    "Show Test Results",
    "Agents Dashboard",
    () => setPanel("tests"),
  );
  // Saved per workspace; the workspace state writer coalesces a drag into one write.
  const resize = (next: Sizes) => {
    setSizes(next);
    updateWorkspaceState(host, editor.workspace, "dashboard", next);
  };
  const select = (id: string) => dashboardStore.setState({ selected: id });
  const onKeyDown = (event: KeyboardEvent<HTMLDivElement>) => {
    if (event.key === "Enter" && selected) {
      event.preventDefault();
      void Promise.resolve(runCommand("dashboard.openAgent")).catch(showError);
      return;
    }
    const step =
      event.key === "ArrowDown" ? 1 : event.key === "ArrowUp" ? -1 : 0;
    if (!step) return;
    event.preventDefault();
    let next = active + step;
    while (next >= 0 && next < items.length && !("row" in items[next]))
      next += step;
    const line = items[next];
    if (line && "row" in line) select(line.id);
  };
  const row = rows.find(({ id }) => id === selected);

  return (
    <section
      className={styles.dashboard}
      aria-label="Agents Dashboard"
      style={{
        gridTemplateRows: `auto minmax(0, 1fr) auto ${sizes.bottomHeight}px`,
      }}
    >
      <header className={styles.header}>
        <h2>Agents Dashboard</h2>
        <span className={styles.muted}>
          Active and recently finished agents of every workspace on this host
        </span>
      </header>
      <div
        className={styles.body}
        style={{
          gridTemplateColumns: `minmax(0, 1fr) auto ${sizes.detailWidth}px`,
        }}
      >
        <div className={styles.table}>
          <div className={styles.columns} aria-hidden="true">
            <span>Agent</span>
            <span>Task</span>
            <span>Environment</span>
            <span>State</span>
            <span>Progress</span>
            <span>Last action</span>
            <span>Files</span>
            <span>Elapsed</span>
            <span>Last error</span>
            <span>Usage</span>
          </div>
          {loaded && !rows.length && (
            <p className={styles.empty}>
              No agent is active or finished in the last 24 hours.
            </p>
          )}
          <VirtualList
            items={items}
            active={active}
            label="Agents"
            itemId={(index) => `dashboard-row-${index}`}
            onKeyDown={onKeyDown}
            render={(line, index) =>
              "heading" in line ? (
                <h3 className={styles.group}>{line.heading}</h3>
              ) : (
                <Row
                  row={line.row}
                  index={index}
                  selected={line.id === selected}
                  now={now}
                  select={() => select(line.id)}
                />
              )
            }
          />
          {hasMore && (
            <Button size="sm" onClick={more}>
              Load More Agents
            </Button>
          )}
        </div>
        <Splitter
          label="Resize agent details"
          vertical
          value={sizes.detailWidth}
          min={LIMITS.detailWidth[0]}
          max={LIMITS.detailWidth[1]}
          change={(value) =>
            resize({ ...sizes, detailWidth: clamp("detailWidth", value) })
          }
        />
        <aside className={styles.detail} aria-label="Agent details">
          {row ? (
            <AgentDetail key={row.id} row={row} context={context} now={now} />
          ) : (
            <p className={styles.empty}>Select an agent to see its details.</p>
          )}
        </aside>
      </div>
      <Splitter
        label="Resize bottom panel"
        vertical={false}
        value={sizes.bottomHeight}
        min={LIMITS.bottomHeight[0]}
        max={LIMITS.bottomHeight[1]}
        change={(value) =>
          resize({ ...sizes, bottomHeight: clamp("bottomHeight", value) })
        }
      />
      <div className={styles.bottom}>
        <div
          role="tablist"
          aria-label="Dashboard panel"
          className={styles.tabs}
        >
          <button
            type="button"
            role="tab"
            aria-selected={panel === "activity"}
            onClick={showActivity}
          >
            Activity
          </button>
          <button
            type="button"
            role="tab"
            aria-selected={panel === "tests"}
            onClick={showTests}
          >
            Test Results
          </button>
        </div>
        <div className={styles.panelBody} role="tabpanel">
          {panel === "activity" ? (
            <Timeline
              editor={editor}
              agents={agents}
              missions={missions}
              allWorkspaces
            />
          ) : (
            <TestResults rows={rows} select={select} />
          )}
        </div>
      </div>
    </section>
  );
}
