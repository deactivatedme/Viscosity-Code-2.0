import { chatGroup, chatGroups } from "../chat/model";
import { useAction } from "../../shell/useAction";
import type { AgentAdapterInfo } from "../../protocol/generated/AgentAdapterInfo";
import { Ellipsis, RefreshCw } from "lucide-react";
import { useEffect, useRef, useState } from "react";
import {
  Button,
  IconButton,
  TextInput,
} from "../../design/primitives/controls";
import { showMenu } from "../../design/primitives/Menu";
import type { AgentSession } from "../../protocol/generated/AgentSession";
import { registerCommand, runCommand } from "../../shell/commands";
import { showError } from "../../shell/toasts";
import { useText } from "../voice/strings";
import { Switch } from "../../design/primitives/settingsControls";
import { missionStore } from "../missions/MissionUI";
import { agentStore } from "./AgentUI";
import { useSetting } from "../settings/settingsStore";
import { availability, visibleAdapters } from "./catalog";
import type { AgentUI } from "./AgentUI";
import { codeshareStore } from "../codeshare/store";
import { ProposalBadge } from "../codeshare/SharedSessions";
import { VirtualList } from "../../design/primitives/VirtualList";
import styles from "./agents.module.css";

/** Height of one session row in the IDE list: a title line and a facts line. */
const SESSION_ROW_HEIGHT = 56;
import { lifecycleText } from "./sessionFacts";
import { DevinSessionRows } from "../devin/DevinSessionRows";

function relative(timestamp: string) {
  const minutes = Math.max(
    0,
    Math.floor((Date.now() - Date.parse(timestamp)) / 60_000),
  );
  return minutes < 1
    ? "just now"
    : minutes < 60
      ? `${minutes}m ago`
      : minutes < 1440
        ? `${Math.floor(minutes / 60)}h ago`
        : `${Math.floor(minutes / 1440)}d ago`;
}

export function AgentSidebar({
  ui,
  chat = false,
}: {
  ui: AgentUI;
  chat?: boolean;
}) {
  const { adapters, sessions, selected, probing, query, recovering } =
    agentStore();
  const [showMissionSessions, setShowMissionSessions] = useState(false);
  const [showArenaSessions, setShowArenaSessions] = useState(false);
  const missions = missionStore((state) => state.missions);
  const [search, setSearch] = useState(query);
  const [editing, setEditing] = useState<string>();
  const [activeRow, setActiveRow] = useState(-1);
  const target = useRef<AgentSession | undefined>(undefined);
  const newChat = useText("agents.newChat");
  const showCli = useSetting("agents.showCliIntegrations");
  const guest = codeshareStore((state) => state.controller?.guest === true);
  useEffect(() => {
    const timer = setTimeout(() => void ui.list(search).catch(showError), 250);
    return () => clearTimeout(timer);
  }, [ui, search]);
  useEffect(() => {
    const commands = [
      registerCommand({
        id: "agents.toggleMissionSessions",
        title: "Show mission sessions",
        category: "Agents",
        hidden: true,
        run: () => setShowMissionSessions((shown) => !shown),
      }),
      registerCommand({
        id: "agents.refresh",
        title: "Refresh Adapters",
        category: "Agents",
        run: () => ui.refresh().catch(showError),
      }),
      registerCommand({
        id: "agents.renameSelected",
        title: "Rename",
        category: "Agents",
        hidden: true,
        run: () => setEditing(target.current?.id),
      }),
      ...(["markdown", "json"] as const).map((format) =>
        registerCommand({
          id: `agents.export.${format}`,
          title:
            format === "markdown" ? "Export as Markdown" : "Export as JSON",
          category: "Agents",
          hidden: true,
          async run() {
            if (target.current)
              await ui.export(target.current, format).catch(showError);
          },
        }),
      ),
      registerCommand({
        id: "agents.deleteSelected",
        title: "Delete",
        category: "Agents",
        hidden: true,
        async run() {
          if (target.current) await ui.remove(target.current).catch(showError);
        },
      }),
    ];
    return () => commands.forEach((stop) => stop());
  }, [ui]);

  const adapterPanel = (
    <>
      <header>
        <h2>Agents</h2>
        <IconButton
          size="sm"
          label="Refresh adapters"
          onClick={() => void runCommand("agents.refresh")}
        >
          <RefreshCw size={14} />
        </IconButton>
      </header>
      <div className={styles.adapters}>
        {probing && !adapters.length && <p>Checking installed agents…</p>}
        {visibleAdapters(adapters, showCli)
          .filter(({ descriptor }) => descriptor.kind !== "http-api")
          .map(({ descriptor, status }) => {
            const state = availability({ descriptor, status });
            return (
              <section
                className={styles.adapter}
                key={descriptor.id}
                aria-label={descriptor.name}
              >
                <div className={styles.adapterName}>{descriptor.name}</div>
                <div>{state.text}</div>
                {status.installed &&
                  status.version &&
                  !state.text.includes(status.version) && (
                    <div>{status.version}</div>
                  )}
                {descriptor.note && <div>{descriptor.note}</div>}
                {state.kind === "install" && (
                  <InstallAdapter ui={ui} item={{ descriptor, status }} />
                )}
                {status.problems.map((problem) => (
                  <div key={problem}>{problem}</div>
                ))}
                {status.installed &&
                  status.auth.state !== "authenticated" &&
                  (descriptor.kind !== "acp" ||
                    (["cursor-acp", "devin-acp"].includes(descriptor.id) &&
                      status.auth.state === "unauthenticated")) && (
                    <Button
                      size="sm"
                      onClick={() =>
                        void ui.signIn({ descriptor, status }).catch(showError)
                      }
                    >
                      Sign In in Terminal
                    </Button>
                  )}
              </section>
            );
          })}
      </div>
    </>
  );
  function sessionMenu(
    session: AgentSession,
    position: Parameters<typeof showMenu>[0],
  ) {
    target.current = session;
    showMenu(position, [
      { command: "agents.renameSelected" },
      { command: "agents.export.markdown" },
      { command: "agents.export.json" },
      { separator: true },
      { command: "agents.deleteSelected" },
    ]);
  }
  const visibleSessions = sessions.filter(
    (session) =>
      (showMissionSessions || !session.missionId) &&
      (showArenaSessions || !session.arenaId),
  );
  function row(session: AgentSession | string) {
    if (typeof session === "string")
      return (
        <h3 key={session} className={styles.sessionGroup}>
          {session}
        </h3>
      );
    const mission = missions.find((m) => m.id === session.missionId);
    const label =
      adapters.find(({ descriptor }) => descriptor.id === session.adapterId)
        ?.descriptor.name ??
      (session.adapterId.startsWith("api:")
        ? guest
          ? "API account"
          : "API account unavailable"
        : session.adapterId);
    return editing === session.id ? (
      <form
        key={session.id}
        onSubmit={(event) => {
          event.preventDefault();
          const form = new FormData(event.currentTarget);
          void ui
            .update({
              sessionId: session.id,
              title: String(form.get("title")),
            })
            .then(() => setEditing(undefined))
            .catch(showError);
        }}
      >
        <TextInput
          name="title"
          aria-label="Rename session"
          defaultValue={session.title}
          autoFocus
          onKeyDown={(event) => {
            if (event.key === "Escape") setEditing(undefined);
          }}
        />
      </form>
    ) : (
      <div key={session.id} className={styles.sessionRow}>
        <button
          type="button"
          key={session.id}
          className={styles.session}
          aria-pressed={selected?.id === session.id}
          onClick={() => void ui.select(session.id).catch(showError)}
          onContextMenu={(event) => {
            event.preventDefault();
            event.currentTarget.focus();
            sessionMenu(session, { x: event.clientX, y: event.clientY });
          }}
        >
          <span className={styles.sessionTitle}>{session.title}</span>
          <ProposalBadge sessionId={session.id} />
          {session.status !== "idle" && (
            <span
              className={styles.dot}
              data-status={session.status}
              aria-label={session.status}
            />
          )}
          {!chat && (
            <small>
              {label} ·{" "}
              {lifecycleText(
                session,
                recovering && selected?.id === session.id,
              )}{" "}
              · {relative(session.updatedAt)}
              {mission && ` · ${mission.title}`}
            </small>
          )}
        </button>
        {chat && (
          <IconButton
            label={`Options for ${session.title}`}
            className={styles.rowMenu}
            onClick={(event) =>
              sessionMenu(session, { anchor: event.currentTarget })
            }
          >
            <Ellipsis size={14} />
          </IconButton>
        )}
      </div>
    );
  }
  return (
    <section
      className={styles.sidebar}
      aria-label="Agents view"
      data-chat={chat}
    >
      {chat ? (
        <header>
          <h2>Chats</h2>
          {!guest && (
            <IconButton
              label="Chat options"
              size="sm"
              onClick={(event) =>
                showMenu({ anchor: event.currentTarget }, [
                  { command: "timeline.open", label: "Agent Timeline" },
                  { command: "arena.new" },
                  { command: "arena.scoreboard" },
                  { command: "devin.open" },
                  { separator: true },
                  {
                    command: "agents.toggleMissionSessions",
                    checked: showMissionSessions,
                  },
                ])
              }
            >
              <Ellipsis size={16} />
            </IconButton>
          )}
        </header>
      ) : guest ? null : (
        <>
          <Button size="sm" onClick={() => void runCommand("timeline.open")}>
            Agent Timeline
          </Button>
          <Button size="sm" onClick={() => void runCommand("arena.new")}>
            Compare Agents…
          </Button>
          <Button size="sm" onClick={() => void runCommand("arena.scoreboard")}>
            Arena Scoreboard
          </Button>
          <Button size="sm" onClick={() => void runCommand("devin.open")}>
            Devin Cloud
          </Button>
        </>
      )}
      {!chat && !guest && adapterPanel}
      {!chat && (
        <header>
          <h2>{guest ? "Shared sessions" : "Sessions"}</h2>
          {!guest && (
            <Button
              size="sm"
              variant="primary"
              onClick={() => void runCommand("agents.newChat")}
            >
              {newChat}
            </Button>
          )}
        </header>
      )}
      {!guest && (
        <div className={styles.search}>
          <TextInput
            aria-label="Search sessions"
            placeholder="Search sessions"
            value={search}
            onChange={(event) => setSearch(event.target.value)}
          />
        </div>
      )}
      {!chat && !guest && (
        <div className={styles.search}>
          Show mission sessions{" "}
          <Switch
            label="Show mission sessions"
            checked={showMissionSessions}
            onChange={setShowMissionSessions}
          />
        </div>
      )}
      {sessions.some((session) => session.arenaId) && (
        <div className={styles.search}>
          Show Arena sessions{" "}
          <Switch
            label="Show Arena sessions"
            checked={showArenaSessions}
            onChange={setShowArenaSessions}
          />
        </div>
      )}
      <div className={styles.sessionList}>
        {chat ? (
          chatGroups
            .flatMap((group) => {
              const items = visibleSessions.filter(
                (session) => chatGroup(session.updatedAt) === group,
              );
              return items.length ? [group, ...items] : [];
            })
            .map(row)
        ) : (
          // The IDE list can grow without bound: only the rows in view are rendered.
          <VirtualList
            items={visibleSessions}
            active={activeRow}
            rowHeight={SESSION_ROW_HEIGHT}
            label="Sessions"
            itemId={(index) =>
              `agent-session-${visibleSessions[index]?.id ?? index}`
            }
            render={(session) => row(session)}
            onKeyDown={(event) => {
              const step =
                event.key === "ArrowDown"
                  ? 1
                  : event.key === "ArrowUp"
                    ? -1
                    : 0;
              const target = visibleSessions[activeRow];
              if (event.key === "Enter" && target) {
                event.preventDefault();
                void ui.select(target.id).catch(showError);
              }
              if (!step) return;
              event.preventDefault();
              setActiveRow((index) =>
                Math.min(visibleSessions.length - 1, Math.max(0, index + step)),
              );
            }}
          />
        )}
        {!guest &&
          (chat ? (
            <DevinSessionRows relative={relative} detailed={false} />
          ) : (
            <div className={styles.trackedRows}>
              <DevinSessionRows relative={relative} detailed />
            </div>
          ))}
      </div>
      {chat && !guest && (
        <details className={styles.adaptersDisclosure}>
          <summary>Agents</summary>
          {adapterPanel}
        </details>
      )}
    </section>
  );
}

function InstallAdapter({ ui, item }: { ui: AgentUI; item: AgentAdapterInfo }) {
  const install = useAction(
    `agents.install.${item.descriptor.id}`,
    "Install in Terminal",
    "Agents",
    () => ui.installAdapter(item),
  );
  return (
    <Button size="sm" onClick={install}>
      Install in Terminal
    </Button>
  );
}
