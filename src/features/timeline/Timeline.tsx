import { useEffect, useState } from "react";
import {
  ArrowRightLeft,
  BookOpen,
  CircleAlert,
  Files,
  GitBranch,
  LockKeyhole,
  MessageSquare,
  Terminal,
  Wrench,
} from "lucide-react";
import { Button, TextInput } from "../../design/primitives/controls";
import { VirtualList } from "../../design/primitives/VirtualList";
import type { TimelineEntry } from "../../protocol/generated/TimelineEntry";
import type { EditorSession } from "../editor/EditorSession";
import type { AgentUI } from "../agents/AgentUI";
import { agentStore } from "../agents/AgentUI";
import type { MissionUI } from "../missions/MissionUI";
import { missionStore } from "../missions/MissionUI";
import { showCheckpoint } from "../checkpoints/Checkpoints";
import { gitPath } from "../git/status";
import { showError, showToast } from "../../shell/toasts";
import { useAction } from "../../shell/useAction";
import styles from "./timeline.module.css";
import { lifecycleText } from "../agents/sessionFacts";

const labels: Record<string, string> = {
  message: "Message",
  tool: "Tool",
  file_change: "File change",
  command: "Command",
  test: "Test",
  permission: "Permission",
  error: "Error",
  approval: "Approval",
  mission: "Mission",
  checkpoint: "Checkpoint",
  handoff: "Handoff",
};
const icons = {
  message: MessageSquare,
  tool: Wrench,
  file_change: Files,
  command: Terminal,
  error: CircleAlert,
  permission: LockKeyhole,
  mission: GitBranch,
  checkpoint: BookOpen,
  handoff: ArrowRightLeft,
};
type Row =
  { id: string; heading: string } | { id: string; entry: TimelineEntry };

function rows(entries: TimelineEntry[]) {
  const lines: Row[] = [];
  let previous = "";
  for (const entry of entries) {
    const day = new Date(entry.ts).toLocaleDateString(undefined, {
      weekday: "long",
      year: "numeric",
      month: "long",
      day: "numeric",
    });
    if (day !== previous) {
      lines.push({ id: `day:${day}`, heading: day });
      previous = day;
    }
    lines.push({ id: entry.id, entry });
  }
  return lines;
}

export function Timeline({
  editor,
  agents,
  missions,
  allWorkspaces = false,
}: {
  editor: EditorSession;
  agents?: AgentUI;
  missions?: MissionUI;
  /** Every agent's activity, whatever its workspace (the dashboard's activity panel). */
  allWorkspaces?: boolean;
}) {
  const host = editor.connection,
    workspaceId = allWorkspaces ? undefined : editor.workspace.id;
  // Two timelines can be open at once: each registers its own commands.
  const scope = allWorkspaces ? "dashboard.timeline" : "timeline";
  const [kinds, setKinds] = useState<string[]>([]);
  const [text, setText] = useState("");
  const [entries, setEntries] = useState<TimelineEntry[]>([]);
  const [hasMore, setMore] = useState(false);
  const [active, setActive] = useState(-1);
  const adapters = agentStore((state) => state.adapters);
  const sessions = agentStore((state) => state.sessions);
  const missionItems = missionStore((state) => state.missions);
  useEffect(() => {
    let live = true,
      timer: ReturnType<typeof setTimeout> | undefined;
    let clear = true;
    function refresh() {
      clearTimeout(timer);
      timer = setTimeout(() => {
        const reset = clear;
        clear = false;
        void host
          .call("timeline.query", { workspaceId, kinds, text: text.trim() })
          .then((result) => {
            if (!live) return;
            setEntries((prior) => {
              if (reset) return result.entries;
              const refreshed = new Set(result.entries.map(({ id }) => id));
              return [
                ...result.entries,
                ...prior.filter(
                  (entry) =>
                    !refreshed.has(entry.id) &&
                    entry.ts < (result.entries.at(-1)?.ts ?? ""),
                ),
              ];
            });
            if (reset) setActive(-1);
            setMore((previous) =>
              reset ? result.hasMore : previous || result.hasMore,
            );
          })
          .catch(showError);
      }, 80);
    }
    const stops = [
      host.on("agents.event", (event) => {
        if (event.seq !== null) refresh();
      }),
      host.on("missions.log", refresh),
      host.on("host.eventsLost", refresh),
      host.on("checkpoints.changed", ({ workspaceId: id }) => {
        if (!workspaceId || id === workspaceId) refresh();
      }),
    ];
    refresh();
    return () => {
      live = false;
      clearTimeout(timer);
      stops.forEach((stop) => stop());
    };
  }, [host, workspaceId, kinds, text]);
  const more = useAction(
    `${scope}.more`,
    "Load Older Entries",
    "Timeline",
    async () => {
      const last = entries.at(-1);
      if (!last) return;
      const result = await host.call("timeline.query", {
        workspaceId,
        kinds,
        text: text.trim(),
        before: last.ts,
        beforeId: last.id,
      });
      setEntries((prior) => [...prior, ...result.entries]);
      setMore(result.hasMore);
    },
  );
  async function open(entry: TimelineEntry) {
    // An entry of another workspace opens in that workspace, not here.
    if (entry.workspaceId !== editor.workspace.id)
      return void showToast(
        "This entry belongs to another workspace. Open that workspace to see it.",
      );
    if (entry.kind === "file_change" && entry.path) {
      const path = entry.path;
      editor.open(
        /^(\/|[a-z]:[\\/]|\\\\)/i.test(path)
          ? path
          : gitPath(editor.workspace.rootPath, path),
      );
    } else if (entry.kind === "checkpoint" && entry.checkpointId) {
      await showCheckpoint(entry.checkpointId);
    } else if (
      entry.id.startsWith("mission:") ||
      entry.id.startsWith("validation:")
    ) {
      if (entry.missionId)
        missions?.open(entry.missionId, entry.taskKey ?? undefined);
    } else if (entry.sessionId && agents) {
      await agents.focusTimeline(
        entry.sessionId,
        Number(entry.id.split(":")[2]),
      );
    }
  }
  const lines = rows(entries);
  const openKey = active >= 0 && lines[active];
  const invoke = useAction(
    `${scope}.openEntry`,
    "Open Timeline Entry",
    "Timeline",
    async () => {
      if (openKey && "entry" in openKey) await open(openKey.entry);
    },
  );
  return (
    <section
      className={styles.timeline}
      aria-label={allWorkspaces ? "Activity of all agents" : "Agent Timeline"}
    >
      {!allWorkspaces && <h2>Agent Timeline</h2>}
      <div className={styles.filters}>
        <TextInput
          aria-label="Search timeline"
          placeholder="Search timeline"
          value={text}
          onChange={(event) => setText(event.target.value)}
        />
        {Object.entries(labels).map(([kind, label]) => (
          <Button
            key={kind}
            size="sm"
            aria-pressed={kinds.includes(kind)}
            onClick={() =>
              setKinds((prior) =>
                prior.includes(kind)
                  ? prior.filter((item) => item !== kind)
                  : [...prior, kind],
              )
            }
          >
            {label}
          </Button>
        ))}
      </div>
      {!entries.length && (
        <p className={styles.empty}>No timeline entries match.</p>
      )}
      <VirtualList
        items={lines}
        active={active}
        rowHeight={52}
        label="Timeline entries"
        itemId={(index) => `timeline-item-${index}`}
        onKeyDown={(event) => {
          if (event.key === "Enter" && openKey && "entry" in openKey) {
            event.preventDefault();
            invoke();
          }
          const step =
            event.key === "ArrowDown" ? 1 : event.key === "ArrowUp" ? -1 : 0;
          if (!step) return;
          event.preventDefault();
          let next = active + step;
          while (next >= 0 && next < lines.length && !("entry" in lines[next]))
            next += step;
          if (next >= 0 && next < lines.length) setActive(next);
        }}
        render={(row, index) => {
          if ("heading" in row)
            return <h3 className={styles.day}>{row.heading}</h3>;
          const entry = row.entry;
          const session = sessions.find(({ id }) => id === entry.sessionId);
          const adapter =
            adapters.find(
              ({ descriptor }) => descriptor.id === session?.adapterId,
            )?.descriptor.name ?? session?.adapterId;
          const mission = missionItems.find(
            ({ id }) => id === entry.missionId,
          )?.title;
          return (
            <TimelineRow
              scope={scope}
              entry={entry}
              index={index}
              active={active === index}
              secondary={[
                adapter,
                session && lifecycleText(session, false),
                mission,
                entry.taskKey,
                entry.workspaceId !== editor.workspace.id && "Other workspace",
              ]
                .filter(Boolean)
                .join(" · ")}
              open={() => open(entry)}
            />
          );
        }}
      />
      {hasMore && (
        <Button size="sm" onClick={more}>
          Load Older Entries
        </Button>
      )}
    </section>
  );
}
function TimelineRow({
  scope,
  entry,
  index,
  active,
  secondary,
  open,
}: {
  scope: string;
  entry: TimelineEntry;
  index: number;
  active: boolean;
  secondary: string;
  open(): Promise<void>;
}) {
  const action = useAction(
    `${scope}.entry:${entry.id}`,
    "Open Timeline Entry",
    "Timeline",
    open,
  );
  const Icon = icons[entry.kind as keyof typeof icons] ?? BookOpen;
  return (
    <button
      type="button"
      role="treeitem"
      aria-selected={active}
      id={`timeline-item-${index}`}
      tabIndex={-1}
      className={styles.row}
      onClick={action}
    >
      <time dateTime={entry.ts}>
        {new Date(entry.ts).toLocaleTimeString([], {
          hour: "2-digit",
          minute: "2-digit",
        })}
      </time>
      <Icon size={14} aria-hidden="true" />
      <span>
        <strong>{entry.title}</strong>
        <small>
          {[
            labels[entry.kind] ?? entry.kind,
            secondary,
            entry.detail !== entry.title ? entry.detail : null,
          ]
            .filter(Boolean)
            .join(" · ")}
        </small>
      </span>
    </button>
  );
}
