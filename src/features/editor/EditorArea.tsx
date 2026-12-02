import { ArchitectureMap } from "../intelligence/IntelligenceView";
import { ProjectMemory } from "../intelligence/Memory";
import { WorkflowsPanel } from "../workflows/WorkflowsPanel";
import { DevinPanel } from "../devin/DevinPanel";
import { HealthPanel } from "../health/HealthPanel";
import { ExternalFile } from "../lsp/ExternalFile";
import { ArenaBoard } from "../arena/ArenaBoard";
import { ArenaForm } from "../arena/ArenaForm";
import { Scoreboard } from "../arena/Scoreboard";
import { Timeline } from "../timeline/Timeline";
import type { AgentUI } from "../agents/AgentUI";
import { CheckpointDiffPane } from "../checkpoints/CheckpointDiffPane";
import { ServerView } from "../remote/RemoteView";
import { LOCAL_HOST, remoteStore } from "../remote/RemoteUI";
import type { RemoteNavigation } from "../remote/RemoteUI";
import type { ServerProfile } from "../../protocol/generated/ServerProfile";
import { ThemeStudio } from "../themeStudio/ThemeStudio";
import { StatsCard } from "../stats/StatsCard";
import { StackPanel } from "../stack/StackPanel";
import type { StackUI } from "../stack/StackUI";
import { useText } from "../voice/strings";
import { X } from "lucide-react";
import { useEffect, useRef } from "react";
import type { PointerEvent } from "react";
import { Button, IconButton } from "../../design/primitives/controls";
import { registerCommand, runCommand } from "../../shell/commands";
import { showMenu } from "../../design/primitives/Menu";
import { useShortcut } from "../../shell/keybindings";
import { editorStore } from "./documents";
import type { Document, ReadyDocument } from "./documents";
import { EDITOR_READ_LIMIT } from "./EditorDocuments";
import type { EditorSession } from "./EditorSession";
import { fileName } from "./groups";
import type { Group } from "./groups";
import { SettingsView } from "../settings/SettingsView";
import { GitDiffPane } from "../git/GitDiffPane";
import { MissionBoard } from "../missions/MissionBoard";
import { MissionForm } from "../missions/MissionForm";
import { RefDiffPane } from "../missions/RefDiffPane";
import { missionStore } from "../missions/MissionUI";
import type { MissionUI } from "../missions/MissionUI";
import { describeTab, editableTab, readRefDiff, workspaceFile } from "./tabs";
import { Dashboard } from "../dashboard/Dashboard";
import { AuditLog } from "../audit/AuditLog";
import { GitHistory } from "../git/GitHistory";
import { Breadcrumbs } from "./Breadcrumbs";
import { MarkdownPreview } from "./MarkdownPreview";
import { ImagePreview } from "./ImagePreview";
import { MonacoPane } from "./MonacoPane";
import styles from "./editor.module.css";

function Tab({
  session,
  group,
  path,
  selected,
}: {
  session: EditorSession;
  group: string;
  path: string;
  selected: boolean;
}) {
  const settingsTitle = useText("settings.title");
  const tabInfo = describeTab(path);
  const missionName = missionStore((state) =>
    tabInfo.kind === "mission"
      ? state.missions.find(({ id }) => id === tabInfo.path)?.title
      : undefined,
  );
  const serverName = remoteStore((state) =>
    tabInfo.kind === "server"
      ? state.profiles.find(({ id }) => id === tabInfo.path)?.options.name
      : undefined,
  );
  const toolLabel: Partial<Record<typeof tabInfo.kind, string>> = {
    health: "Project Health",
    "architecture-map": "Architecture Map",
    "project-memory": "Project Memory",
    workflows: "Workflows",
    devin: "Devin Cloud",
    arena: "Arena",
    "arena-new": "Compare Agents",
    "arena-scoreboard": "Arena Scoreboard",
    timeline: "Agent Timeline",
    dashboard: "Agents Dashboard",
    audit: "Audit Log",
    "checkpoint-diff": "Checkpoint Diff",
  };
  const doc = editorStore((state) => state.documents.get(tabInfo.path));
  const dirty =
    editableTab(tabInfo) &&
    doc?.loadState === "ready" &&
    "dirty" in doc &&
    doc.dirty;
  const external =
    doc?.loadState === "ready" && "external" in doc && !!doc.external;
  const name =
    tabInfo.kind === "settings" ? settingsTitle : fileName(tabInfo.path);
  const label =
    toolLabel[tabInfo.kind] ??
    (tabInfo.kind === "server"
      ? tabInfo.path === LOCAL_HOST
        ? "This Computer"
        : (serverName ?? "Remote Server")
      : tabInfo.kind === "theme-studio"
        ? "Theme Studio"
        : tabInfo.kind === "stats-card"
          ? "My Viscosity Card"
          : tabInfo.kind === "stack"
            ? "Subscription Stack"
            : tabInfo.kind === "git-history"
              ? tabInfo.path
                ? `History of ${name}`
                : "Git History"
              : tabInfo.kind === "mission-new"
                ? "New Mission"
                : tabInfo.kind === "mission"
                  ? (missionName ?? "Mission")
                  : tabInfo.kind === "ref-diff"
                    ? (() => {
                        // Tasks, arena contestants and history commits all name a commit.
                        const head = readRefDiff(path)?.head;
                        return `${name} (${head ? head.slice(0, 7) : "Working Tree"})`;
                      })()
                    : tabInfo.kind === "git-diff"
                      ? `${name} (${tabInfo.staged ? "Index" : "Working Tree"})`
                      : tabInfo.kind === "diff"
                        ? `${name} ↔ disk`
                        : tabInfo.kind === "markdown-preview"
                          ? `Preview ${name}`
                          : name);
  const tab = useRef<HTMLButtonElement>(null);
  const key = `${group}:${path}`;
  const select = `editor.tab.select:${key}`;
  const close = `editor.tab.close:${key}`;

  useEffect(() => {
    const a = registerCommand({
      category: "Editor",
      id: select,
      title: "Select Tab",
      hidden: true,
      run: () => session.select(path, group),
    });
    const b = registerCommand({
      category: "Editor",
      id: close,
      title: "Close Tab",
      hidden: true,
      run: () => session.close(group, path),
    });
    return () => {
      a();
      b();
    };
  }, [select, close, session, group, path]);
  useEffect(() => {
    if (selected)
      tab.current?.scrollIntoView({ block: "nearest", inline: "nearest" });
  }, [selected]);

  return (
    <div
      className={styles.tab}
      data-selected={selected}
      data-external={external}
      onAuxClick={(event) => {
        if (event.button === 1) {
          event.preventDefault();
          void runCommand(close);
        }
      }}
      onContextMenu={(event) => {
        event.preventDefault();
        void runCommand(select);
        tab.current?.focus();
        showMenu({ x: event.clientX, y: event.clientY }, [
          { command: close, label: "Close" },
          { command: "editor.closeAllTabs" },
          { command: "editor.reopenClosedTab" },
          { separator: true },
          { command: "editor.splitRight" },
        ]);
      }}
    >
      <button
        ref={tab}
        type="button"
        className={styles.tabLabel}
        role="tab"
        aria-selected={selected}
        tabIndex={selected ? 0 : -1}
        title={tabInfo.path || name}
        onClick={() => void runCommand(select)}
      >
        {label}
      </button>
      <div className={styles.tabSlot}>
        {dirty && (
          <span
            className={styles.dot}
            data-dirty=""
            aria-label="Unsaved changes"
          />
        )}
        <IconButton
          label={`Close ${label}`}
          className={styles.close}
          size="sm"
          onClick={() => void runCommand(close)}
        >
          <X size={12} />
        </IconButton>
      </div>
    </div>
  );
}

function ExternalBanner({
  session,
  doc,
  group,
}: {
  session: EditorSession;
  doc: ReadyDocument;
  group: string;
}) {
  const changed = useText("editor.banner.changed");
  const deleted = useText("editor.banner.deleted");
  const tag = `${group}:${doc.path}`;
  useEffect(() => {
    const controls = [
      registerCommand({
        category: "Editor",
        id: `compare:${tag}`,
        title: "Compare",
        hidden: true,
        run: () => session.compare(doc.path),
      }),
      registerCommand({
        category: "Editor",
        id: `reload:${tag}`,
        title: "Reload From Disk",
        hidden: true,
        async run() {
          await session.reload(doc.path);
        },
      }),
      registerCommand({
        category: "Editor",
        id: `keep:${tag}`,
        title: "Keep Mine",
        hidden: true,
        run: () => session.keepMine(doc.path),
      }),
      registerCommand({
        category: "Editor",
        id: `restore:${tag}`,
        title: "Save To Restore",
        hidden: true,
        async run() {
          await session.save(doc.path, { restore: true });
        },
      }),
      registerCommand({
        category: "Editor",
        id: `close:${tag}`,
        title: "Close",
        hidden: true,
        run: () => session.close(group, doc.path),
      }),
    ];
    return () => controls.forEach((stop) => stop());
  }, [tag, session, group, doc.path]);
  const action = (id: string, label: string) => (
    <Button
      key={id}
      variant="ghost"
      size="sm"
      onClick={() => void runCommand(`${id}:${tag}`)}
    >
      {label}
    </Button>
  );
  return (
    <div className={styles.banner}>
      <span>{doc.external === "deleted" ? deleted : changed}</span>
      <div>
        {doc.external === "deleted"
          ? [action("restore", "Save To Restore"), action("close", "Close")]
          : [
              action("compare", "Compare"),
              action("reload", "Reload From Disk"),
              action("keep", "Keep Mine"),
            ]}
      </div>
    </div>
  );
}

function ReadFailure({
  session,
  doc,
  group,
}: {
  session: EditorSession;
  doc: Document;
  group: string;
}) {
  const binary = useText("editor.binary");
  const error =
    typeof doc.loadState === "object" ? doc.loadState.error : undefined;
  const details = error?.details as { size?: unknown } | undefined;
  const size = typeof details?.size === "number" ? details.size : undefined;
  const command = `editor.retry:${group}:${doc.path}`;
  const tooLarge = error?.code === "too_large";
  const retry =
    error?.code !== "binary_file" &&
    (!tooLarge || (size !== undefined && size <= EDITOR_READ_LIMIT));
  useEffect(() => {
    if (!retry) return;
    return registerCommand({
      category: "Editor",
      id: command,
      title: "Retry Opening File",
      hidden: true,
      run() {
        if (tooLarge && size !== undefined) session.openAnyway(doc.path, size);
        else return session.load(doc.path);
      },
    });
  }, [command, session, doc.path, retry, tooLarge, size]);
  if (!error) return null;
  const sizeMb =
    size === undefined ? undefined : Number((size / (1024 * 1024)).toFixed(1));
  return (
    <div className={styles.message}>
      <p>
        {error.code === "binary_file"
          ? binary
          : tooLarge && sizeMb !== undefined
            ? retry
              ? `This file is ${sizeMb} MB. Files over 20 MB are not opened automatically.`
              : `This file is ${sizeMb} MB and is too large to edit here.`
            : error.message}
      </p>
      {retry && (
        <Button size="sm" onClick={() => void runCommand(command)}>
          {tooLarge ? "Open Anyway" : "Retry"}
        </Button>
      )}
    </div>
  );
}

function EditorGroup({
  session,
  group,
  index,
  active,
  missions,
  agents,
  stack,
  remote,
  attachRemote,
}: {
  session: EditorSession;
  group: Group;
  index: number;
  active: boolean;
  missions?: MissionUI;
  agents?: AgentUI;
  stack?: StackUI;
  remote?: RemoteNavigation;
  attachRemote: (
    profile: ServerProfile,
    connectionId: string,
    directory: string,
  ) => Promise<void>;
}) {
  const settingsTitle = useText("settings.title");
  const path = group.activePath;
  const tab = path ? describeTab(path) : undefined;
  const diff = tab?.kind === "diff" && path ? session.getDiff(path) : undefined;
  const doc = editorStore((state) => state.documents.get(tab?.path ?? ""));
  const ready = doc?.loadState === "ready" && "model" in doc ? doc : undefined;
  const strip = useRef<HTMLDivElement>(null);

  useEffect(() => {
    const node = strip.current;
    if (!node) return;
    const wheel = (event: WheelEvent) => {
      if (
        node.scrollWidth <= node.clientWidth ||
        Math.abs(event.deltaX) >= Math.abs(event.deltaY)
      )
        return;
      event.preventDefault();
      node.scrollLeft += event.deltaY;
    };
    node.addEventListener("wheel", wheel, { passive: false });
    return () => node.removeEventListener("wheel", wheel);
  }, []);

  return (
    <section
      className={styles.group}
      aria-label={`Editor group ${index + 1}`}
      data-active={active}
    >
      <div
        className={styles.tabs}
        role="tablist"
        aria-label={`Tabs in group ${index + 1}`}
        ref={strip}
      >
        {group.tabs.map((tab) => (
          <Tab
            key={tab}
            session={session}
            group={group.id}
            path={tab}
            selected={tab === path}
          />
        ))}
      </div>
      {tab && workspaceFile(tab) && (
        <Breadcrumbs
          session={session}
          group={group.id}
          path={tab.path}
          active={active}
        />
      )}
      <div
        className={styles.panel}
        role="tabpanel"
        aria-label={
          tab?.kind === "settings"
            ? settingsTitle
            : tab
              ? fileName(tab.path)
              : undefined
        }
      >
        {ready && tab && editableTab(tab) && ready.external && (
          <ExternalBanner session={session} doc={ready} group={group.id} />
        )}
        {tab?.kind === "architecture-map" ? (
          <ArchitectureMap editor={session} />
        ) : tab?.kind === "project-memory" ? (
          <ProjectMemory editor={session} />
        ) : tab?.kind === "workflows" ? (
          <WorkflowsPanel host={session.connection} mission={missions} />
        ) : tab?.kind === "devin" ? (
          <DevinPanel />
        ) : tab?.kind === "health" ? (
          <HealthPanel editor={session} />
        ) : tab?.kind === "external-file" ? (
          <ExternalFile key={tab.path} session={session} path={tab.path} />
        ) : tab?.kind === "theme-studio" ? (
          <ThemeStudio />
        ) : tab?.kind === "stats-card" ? (
          <StatsCard host={session.connection} workspace={session.workspace} />
        ) : tab?.kind === "stack" && stack ? (
          <StackPanel ui={stack} />
        ) : tab?.kind === "mission-new" && missions ? (
          <MissionForm ui={missions} />
        ) : tab?.kind === "mission" && missions ? (
          <MissionBoard key={tab.path} ui={missions} id={tab.path} />
        ) : tab?.kind === "ref-diff" && path ? (
          <RefDiffPane
            key={path}
            session={session}
            group={group.id}
            tab={path}
          />
        ) : tab?.kind === "server" && remote && !remote.attached && path ? (
          <ServerView
            id={tab.path}
            navigation={remote}
            attach={attachRemote}
            close={() => {
              void session.close(group.id, path);
            }}
          />
        ) : tab?.kind === "arena" ? (
          <ArenaBoard
            key={tab.path}
            id={tab.path}
            editor={session}
            agents={agents}
          />
        ) : tab?.kind === "arena-new" ? (
          <ArenaForm editor={session} />
        ) : tab?.kind === "arena-scoreboard" ? (
          <Scoreboard editor={session} />
        ) : tab?.kind === "timeline" ? (
          <Timeline editor={session} agents={agents} missions={missions} />
        ) : tab?.kind === "dashboard" ? (
          <Dashboard editor={session} agents={agents} missions={missions} />
        ) : tab?.kind === "audit" ? (
          <AuditLog editor={session} />
        ) : tab?.kind === "git-history" ? (
          <GitHistory key={tab.path} editor={session} path={tab.path} />
        ) : tab?.kind === "checkpoint-diff" && path ? (
          <CheckpointDiffPane
            key={path}
            session={session}
            group={group.id}
            id={tab.path}
            tab={path}
          />
        ) : tab?.kind === "settings" ? (
          <SettingsView
            host={session.connection}
            root={session.workspace.rootPath}
            open={(path) => session.open(path, group.id)}
          />
        ) : tab?.kind === "image" ? (
          <ImagePreview
            key={tab.path}
            host={session.connection}
            path={tab.path}
            label={fileName(tab.path)}
          />
        ) : tab?.kind === "git-diff" && path ? (
          <GitDiffPane
            key={path}
            session={session}
            group={group.id}
            tabKey={path}
            path={tab.path}
            staged={!!tab.staged}
            ready={ready}
          />
        ) : ready && tab?.kind === "markdown-preview" ? (
          <MarkdownPreview
            key={tab.path}
            session={session}
            group={group.id}
            doc={ready}
          />
        ) : ready && path ? (
          <MonacoPane
            key={path}
            session={session}
            group={group.id}
            path={path}
            model={ready.model}
            original={diff?.original}
          />
        ) : (
          doc && <ReadFailure session={session} group={group.id} doc={doc} />
        )}
      </div>
    </section>
  );
}

export function EmptyEditor() {
  const empty = useText("editor.empty");
  const palette = useShortcut("palette.show");
  const sidebar = useShortcut("view.toggleSidebar");
  return (
    <div className={styles.empty}>
      <p>{empty}</p>
      <div className={styles.hints}>
        <div>
          <kbd>{palette ?? "—"}</kbd>
          <span>Command Palette</span>
        </div>
        <div>
          <kbd>{sidebar ?? "—"}</kbd>
          <span>Toggle Sidebar</span>
        </div>
      </div>
    </div>
  );
}

export function EditorArea({
  session,
  missions,
  agents,
  stack,
  remote,
  attachRemote,
}: {
  session: EditorSession;
  missions?: MissionUI;
  agents?: AgentUI;
  stack?: StackUI;
  remote?: RemoteNavigation;
  attachRemote: (
    profile: ServerProfile,
    connectionId: string,
    directory: string,
  ) => Promise<void>;
}) {
  const layout = editorStore((state) => state.layout);
  const drag = useRef<{
    index: number;
    start: number;
    sizes: number[];
    left: number;
    right: number;
  } | null>(null);
  if (!layout.groups.some(({ tabs }) => tabs.length)) return <EmptyEditor />;

  function start(event: PointerEvent<HTMLDivElement>, index: number) {
    if (event.button !== 0) return;
    const left =
      event.currentTarget.previousElementSibling?.getBoundingClientRect().width;
    const right =
      event.currentTarget.nextElementSibling?.getBoundingClientRect().width;
    if (!left || !right) return;
    drag.current = {
      index,
      start: event.clientX,
      sizes: [...layout.sizes],
      left,
      right,
    };
    event.currentTarget.setPointerCapture(event.pointerId);
  }

  function resize(event: PointerEvent<HTMLDivElement>) {
    if (!drag.current) return;
    const { index, sizes, left, right, start } = drag.current;
    const spread = sizes[index] + sizes[index + 1];
    const delta = Math.max(
      240 - left,
      Math.min(right - 240, event.clientX - start),
    );
    const first = (spread * (left + delta)) / (left + right);
    const next = sizes.map((value, at) =>
      at === index ? first : at === index + 1 ? spread - first : value,
    );
    session.update({ ...session.layout, sizes: next }, false);
  }

  const tracks = layout.sizes
    .map((size) => `minmax(240px, ${size}fr)`)
    .join(" var(--vc-space-2) ");
  return (
    <div className={styles.groups} style={{ gridTemplateColumns: tracks }}>
      {layout.groups.flatMap((group, index) => [
        <EditorGroup
          key={group.id}
          session={session}
          missions={missions}
          agents={agents}
          stack={stack}
          remote={remote}
          attachRemote={attachRemote}
          group={group}
          index={index}
          active={group.id === layout.activeGroupId}
        />,
        ...(index + 1 < layout.groups.length
          ? [
              <div
                key={`split:${group.id}`}
                className={styles.splitter}
                role="separator"
                aria-label={`Resize groups ${index + 1} and ${index + 2}`}
                aria-orientation="vertical"
                onPointerDown={(event) => start(event, index)}
                onPointerMove={resize}
                onLostPointerCapture={() => {
                  drag.current = null;
                }}
              />,
            ]
          : []),
      ])}
    </div>
  );
}

export function EditorStatus() {
  const path = editorStore(
    (state) =>
      state.layout.groups.find(({ id }) => id === state.layout.activeGroupId)
        ?.activePath,
  );
  const doc = editorStore((state) =>
    path ? state.documents.get(describeTab(path).path) : undefined,
  );
  const status = editorStore((state) => state.status);
  const tab = path ? describeTab(path) : undefined;
  const image = editorStore((state) =>
    tab?.kind === "image" ? state.images.get(tab.path) : undefined,
  );
  if (tab?.kind === "image") {
    if (!image) return null;
    const size =
      image.size < 1024
        ? `${image.size} B`
        : image.size < 1024 * 1024
          ? `${(image.size / 1024).toFixed(1)} KiB`
          : `${(image.size / (1024 * 1024)).toFixed(1)} MiB`;
    return (
      <>
        <span>
          {image.width} × {image.height}
        </span>
        <span>{size}</span>
      </>
    );
  }
  if (!tab || !editableTab(tab)) return null;
  if (doc?.loadState !== "ready" || !("model" in doc) || !status) return null;
  const selection = status.selected ? ` (${status.selected} selected)` : "";
  const items = [
    ["editor.gotoLine", `Ln ${status.line}, Col ${status.column}${selection}`],
    [
      "editor.changeIndentation",
      `${status.spaces ? "Spaces" : "Tab Size"}: ${status.tabSize}`,
    ],
    [
      "editor.changeEncoding",
      doc.encoding.toUpperCase() + (doc.hasBom ? " with BOM" : ""),
    ],
    ["editor.changeEol", doc.eol.toUpperCase()],
    ["editor.changeLanguage", doc.languageName],
  ];
  return (
    <>
      {items.map(([id, label]) => (
        <button
          key={id}
          type="button"
          className={styles.statusButton}
          onClick={() => void runCommand(id)}
        >
          {label}
        </button>
      ))}
    </>
  );
}
