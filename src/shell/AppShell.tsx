import { connectExtensions } from "../features/extensions/contributions";
import { registerContributedCommands } from "../features/extensions/commands";
import { Network } from "lucide-react";
import { connectIntelligence } from "../features/intelligence/client";
import {
  FileDependencies,
  IntelligenceSidebar,
} from "../features/intelligence/IntelligenceView";
import { WorkflowsPanel } from "../features/workflows/WorkflowsPanel";
import { connectHealth, HealthStatus } from "../features/health/HealthPanel";
import {
  connectTasks,
  EnvironmentStatus,
} from "../features/environments/TaskClient";
import { LanguageClient } from "../features/lsp/client";
import { LanguageStatus, ProblemsOutput } from "../features/lsp/components";
import { lspStore } from "../features/lsp/store";
import { ChatFooter, ChatNav } from "../features/chat/ChatChrome";
import { workbenchPixels, workbenchState } from "../features/chat/model";
import { editorStore } from "../features/editor/documents";
import { Maximize2, Minimize2, X } from "lucide-react";
import { pick } from "../design/primitives/QuickPick";
import {
  RemoteSidebar,
  RemoteSecretPrompt,
  ServerView,
} from "../features/remote/RemoteView";
import { remoteStore } from "../features/remote/RemoteUI";
import type { RemoteNavigation } from "../features/remote/RemoteUI";
import { remoteTerminalStore } from "../features/remote/remoteTerminals";
import type { ServerProfile } from "../protocol/generated/ServerProfile";
import { showMenu } from "../design/primitives/Menu";
import remoteStyles from "../features/remote/remote.module.css";
import { NotificationHost } from "../features/notifications/NotificationHost";
import type { NoticeTarget } from "../features/notifications/model";
import { ThemeStudio } from "../features/themeStudio/ThemeStudio";
import { StatsCard } from "../features/stats/StatsCard";
import { ShareHost } from "../features/share/ShareHost";
import { StackUI } from "../features/stack/StackUI";
import { DevinUI } from "../features/devin/DevinUI";
import { DevinPanel } from "../features/devin/DevinPanel";
import { StackPanel, StackSidebar } from "../features/stack/StackPanel";
import { MissionUI } from "../features/missions/MissionUI";
import { MissionSidebar } from "../features/missions/MissionSidebar";
import { GitSession, gitStore } from "../features/git/GitSession";
import { GitBranchStatus, GitView } from "../features/git/GitView";
import { GitBranchDialog } from "../features/git/GitBranchDialog";
import { GithubSession } from "../features/github/GithubSession";
import { PullRequestDialog } from "../features/github/PullRequestDialog";
import { AgentUI, agentStore } from "../features/agents/AgentUI";
import { AgentPanel, AgentStatusBar } from "../features/agents/AgentPanel";
import { AgentSidebar } from "../features/agents/AgentSidebar";
import { getContext } from "./contexts";
import { open as pickFolder } from "@tauri-apps/plugin-dialog";
import {
  Bot,
  Files,
  FolderOpen,
  GitBranch,
  Layers,
  LayoutDashboard,
  ListChecks,
  Search,
  Server,
  Settings,
  Workflow,
} from "lucide-react";
import {
  lazy,
  Suspense,
  useCallback,
  useEffect,
  useLayoutEffect,
  useRef,
  useState,
} from "react";
import type { CSSProperties, PointerEvent } from "react";
import { IconButton } from "../design/primitives/controls";
import { DialogHost } from "../design/primitives/Dialog";
import { MenuHost } from "../design/primitives/Menu";
import { QuickPickHost } from "../design/primitives/QuickPick";
import {
  EditorArea,
  EditorStatus,
  EmptyEditor,
} from "../features/editor/EditorArea";
import { EditorSession } from "../features/editor/EditorSession";
import { registerEditorCommands } from "../features/editor/editorCommands";
import {
  getSetting,
  loadWorkspaceSettings,
  setSetting,
  useSetting,
} from "../features/settings/settingsStore";
import type { FsChange } from "../protocol/generated/FsChange";
import { Explorer } from "../features/explorer/Explorer";
import { FolderDialog } from "../features/workspace/FolderDialog";
import { Welcome } from "../features/workspace/Welcome";
import { toggleFemboyMode } from "../features/settings/femboyMode";
import { StandaloneSettings } from "../features/settings/StandaloneSettings";
import { SearchSession } from "../features/search/SearchSession";
import { SearchView } from "../features/search/SearchView";
import { TerminalSession } from "../features/terminal/TerminalSession";
import { terminalStore } from "../features/terminal/terminalStore";
import { registerTerminalCommands } from "../features/terminal/terminalCommands";
import { workspaceStore } from "../features/workspace/workspaceStore";
import { HostError } from "../host/connection";
import type { HostConnection } from "../host/connection";
import type { HelloResult } from "../protocol/generated/HelloResult";
import type { SettingsResult } from "../protocol/generated/SettingsResult";
import { registerCommand, runCommand } from "./commands";
import { installKeybindings } from "./keybindings";
import { registerPalette, setPaletteFiles } from "./palette";
import { TitleBar } from "./TitleBar";
import { CodeshareController } from "../features/codeshare/controller";
import type { GuestSession } from "../features/codeshare/controller";
import { linkCodeshare } from "../features/codeshare/editorLink";
import { linkSharedTerminals } from "../features/codeshare/SharedTerminals";
import { TooltipHost } from "../design/primitives/Tooltip";
import { showError, showToast, ToastList } from "./toasts";
import {
  LAYOUTS_KEY,
  readLayouts,
  withLayout,
  withoutLayout,
} from "../features/workspace/layouts";
import type { SavedLayout } from "../features/workspace/layouts";
import {
  latestWorkspaceState,
  updateWorkspaceState,
} from "../features/workspace/workspaceState";
import styles from "./shell.module.css";

const RemoteTerminalPanel = lazy(() =>
  import("../features/remote/RemoteTerminalPanel").then((module) => ({
    default: module.RemoteTerminalPanel,
  })),
);
const TerminalPanel = lazy(() => import("../features/terminal/TerminalPanel"));

const SCOPE = "user";
const WIDTH = "layout.sidebarWidth";
const COLLAPSED = "layout.sidebarCollapsed";
const LAST = "lastWorkspaceId";
const clamp = (width: number) =>
  Math.min(520, Math.max(180, Math.round(width)));
type Settings = SettingsResult["values"];

export async function restoreWorkspace(
  host: HostConnection,
  settings: Settings,
  launchPath: string | null,
) {
  try {
    if (launchPath) {
      const workspace = await host.call("workspace.open", { path: launchPath });
      await loadWorkspaceSettings(workspace.id);
      workspaceStore.setState({ workspace, selectedPath: null });
      await host.call("settings.set", {
        scope: SCOPE,
        key: LAST,
        value: workspace.id,
      });
      return;
    }
    if (typeof settings[LAST] !== "string") return;
    const { workspaces } = await host.call("workspace.recent", { limit: 200 });
    const last = workspaces.find(
      ({ id, missing }) => id === settings[LAST] && !missing,
    );
    if (last) {
      const workspace = await host.call("workspace.open", {
        path: last.rootPath,
      });
      await loadWorkspaceSettings(workspace.id);
      workspaceStore.setState({ workspace, selectedPath: null });
    }
  } catch (error) {
    showError(error);
  }
}

export function AppShell({
  host,
  hello,
  remote,
  codeshare,
}: {
  host: HostConnection;
  hello: HelloResult;
  remote?: RemoteNavigation;
  /** Set when this window shows someone else's Codeshare session. */
  codeshare?: GuestSession;
}) {
  const workspace = workspaceStore((state) => state.workspace);
  useEffect(() => {
    const controller = new CodeshareController(host, hello, codeshare);
    return () => controller.dispose();
  }, [host, hello, codeshare]);
  const [modal, setModal] = useState(false);
  const [standaloneSettings, setStandaloneSettings] = useState(false);
  const [standaloneStack, setStandaloneStack] = useState(false);
  const [standaloneUtility, setStandaloneUtility] = useState<
    "theme-studio" | "stats-card" | "workflows" | "devin"
  >();
  const chat = useSetting("layout.mode") === "chat";
  const savedIdeWidth = useSetting(WIDTH);
  const savedChatWidth = useSetting("layout.chatSidebarWidth");
  const savedWidth = chat ? savedChatWidth : savedIdeWidth;
  const savedCollapsed = useSetting(COLLAPSED);
  const [width, setWidth] = useState(savedWidth);
  const [collapsed, setCollapsed] = useState(savedCollapsed);
  const [activeView, setActiveView] = useState<
    | "explorer"
    | "search"
    | "intelligence"
    | "git"
    | "agents"
    | "missions"
    | "stack"
    | "remote"
  >(() => (chat ? "agents" : "explorer"));
  const viewRef = useRef(activeView);
  viewRef.current = activeView;
  const [standaloneServer, setStandaloneServer] = useState<string>();
  const remoteTerminals = remoteTerminalStore((state) => state.tabs.length > 0);
  const showRemoteTerminals = !!remote && !remote.attached && remoteTerminals;
  const hasRemote = !!remote && !remote.attached;
  const [searchFocus, setSearchFocus] = useState<{
    id: number;
    selection?: string;
  }>({ id: 0 });
  const [search, setSearch] = useState<SearchSession>();
  const searchRef = useRef<SearchSession | undefined>(undefined);
  const [git, setGit] = useState<GitSession>();
  const gitRef = useRef<GitSession | undefined>(undefined);
  const gitCount = gitStore((state) => state.count);
  const hasHealth = hello.capabilities.includes("health");
  const hasTasks = hello.capabilities.includes("tasks");
  const hasExtensions = hello.capabilities.includes("extensions");
  const hasIndex = hello.capabilities.includes("index");
  const hasLsp = hello.capabilities.includes("lsp");
  const auxiliaryPanel = lspStore((state) => state.panel);
  const hasGit = hello.capabilities.includes("git");
  const [missions, setMissions] = useState<MissionUI>();
  const missionRef = useRef<MissionUI | undefined>(undefined);
  const hasMissions = hello.capabilities.includes("missions");
  const hasAudit = hello.capabilities.includes("audit");
  const [agentUI, setAgentUI] = useState<AgentUI>();
  const agentRef = useRef<AgentUI | undefined>(undefined);
  const hasStack = hello.capabilities.includes("accounts");
  const [usageSession, setUsageSession] = useState<NoticeTarget>();
  const [stack, setStack] = useState<StackUI>();
  useLayoutEffect(() => {
    if (!hasStack) return;
    const ui = new StackUI(
      host,
      () => agentRef.current,
      (id, workspaceId) =>
        setUsageSession({ kind: "session", id, workspaceId }),
    );
    setStack(ui);
    return () => ui.dispose();
  }, [hasStack, host]);
  const hasDevin = hello.capabilities.includes("devin");
  useLayoutEffect(() => {
    if (!hasDevin) return;
    const ui = new DevinUI(host);
    return () => ui.dispose();
  }, [hasDevin, host]);
  const agentVisible = useSetting("layout.agentPanelVisible");
  const savedAgentWidth = useSetting("layout.agentPanelWidth");
  const [agentWidth, setAgentWidth] = useState(savedAgentWidth);
  const agentDrag = useRef<{ x: number; width: number } | null>(null);
  const agentWidthRef = useRef(agentWidth);
  useEffect(() => {
    agentWidthRef.current = savedAgentWidth;
    setAgentWidth(savedAgentWidth);
  }, [savedAgentWidth]);
  const [session, setSession] = useState<EditorSession>();
  const [terminalSession, setTerminalSession] = useState<TerminalSession>();
  const terminalRef = useRef<TerminalSession | undefined>(undefined);
  const terminalMounted = terminalStore((state) => state.mounted);
  const terminalVisible = terminalStore((state) => state.visible);
  const editorLayout = editorStore((state) => state.layout);
  const editorContent = editorLayout.groups
    .filter((group) => group.tabs.length)
    .map((group) => [group.activePath, group.tabs]);
  const preferredWorkbenchWidth = useSetting("layout.workbenchWidth");
  const [dragWidth, setDragWidth] = useState<number>();
  const workbenchDrag = useRef<
    { x: number; width: number; target: number } | undefined
  >(undefined);
  const maximized = useSetting("layout.workbenchMaximized");
  const [viewport, setViewport] = useState(() => window.innerWidth);
  useEffect(() => {
    const update = () => setViewport(window.innerWidth);
    window.addEventListener("resize", update);
    return () => window.removeEventListener("resize", update);
  }, []);
  const workbenchContent = workspace
    ? editorContent.length ||
      terminalVisible ||
      auxiliaryPanel ||
      showRemoteTerminals
      ? JSON.stringify([
          workspace.id,
          editorContent,
          terminalVisible,
          auxiliaryPanel,
          showRemoteTerminals,
        ])
      : ""
    : standaloneSettings ||
        standaloneStack ||
        standaloneUtility ||
        standaloneServer ||
        showRemoteTerminals
      ? JSON.stringify([
          standaloneSettings,
          standaloneStack,
          standaloneUtility,
          standaloneServer,
          showRemoteTerminals,
        ])
      : "";
  const [dismissed, setDismissed] = useState<string | null>(null);
  const [narrowRestored, setNarrowRestored] = useState<string>();
  const workbench = workbenchState(
    workbenchContent,
    dismissed,
    maximized,
    viewport,
    narrowRestored === workbenchContent,
  );
  const workbenchWidth =
    dragWidth ?? workbenchPixels(preferredWorkbenchWidth, viewport);
  const sessionRef = useRef<EditorSession | undefined>(undefined);
  const smokeStarted = useRef(false);
  useEffect(() => {
    if (
      host.kind !== "tauri" ||
      !("smokePlan" in hello) ||
      smokeStarted.current
    )
      return;
    smokeStarted.current = true;
    void import("../smoke/desktop")
      .then(({ startDesktopSmoke }) =>
        startDesktopSmoke(hello.smokePlan, {
          host,
          editor: () => sessionRef.current,
          terminal: () => terminalRef.current,
        }),
      )
      .catch(console.error);
  }, [hello, host]);
  useLayoutEffect(() => {
    if (!workspace) {
      setSession(undefined);
      setTerminalSession(undefined);
      setAgentUI(undefined);
      setMissions(undefined);
      setSearch(undefined);
      setGit(undefined);
      setActiveView(
        getSetting("layout.mode") === "chat" ? "agents" : "explorer",
      );
      return;
    }
    const next = new EditorSession(
      host,
      workspace,
      hello.os === "windows" ? "\\" : "/",
    );
    sessionRef.current = next;
    setSession(next);
    const languageClient = hasLsp ? new LanguageClient(next) : undefined;
    next.languageClient = languageClient;
    next.indexAvailable = hasIndex;
    const stopIntelligence = hasIndex ? connectIntelligence(next) : undefined;
    const stop = registerEditorCommands(next);
    const stopCodeshare = linkCodeshare(next);
    const stopTasks = hasTasks ? connectTasks(host, workspace.id) : undefined;
    const stopHealth = hasHealth ? connectHealth(next) : undefined;
    const stopTimeline = registerCommand({
      id: "timeline.open",
      title: "Open Agent Timeline",
      category: "Timeline",
      run: () => next.openTimeline(),
    });
    const stopDashboard = registerCommand({
      id: "dashboard.open",
      title: "Open Agents Dashboard",
      category: "Agents Dashboard",
      run: () => next.openDashboard(),
    });
    // Codeshare guests and older hosts have no audit log.
    const stopAudit = hasAudit
      ? registerCommand({
          id: "audit.open",
          title: "Open Audit Log",
          category: "Audit Log",
          run: () => next.openAudit(),
        })
      : undefined;
    const stopArena = registerCommand({
      id: "arena.new",
      title: "Compare Agents…",
      category: "Arena",
      run: () => next.openArena(),
    });
    const stopScoreboard = registerCommand({
      id: "arena.scoreboard",
      title: "Arena Scoreboard",
      category: "Arena",
      run: () => next.openArenaScoreboard(),
    });
    const searchSession = new SearchSession(host, next);
    searchRef.current = searchSession;
    const stopPaletteFiles = setPaletteFiles(searchSession);
    setSearch(searchSession);
    const terminal = new TerminalSession(
      host,
      workspace,
      hello.os === "windows" ? "\\" : "/",
      () => next.focusGroup(next.layout.activeGroupId),
    );
    terminalRef.current = terminal;
    setTerminalSession(terminal);
    const stopSharedTerminals = linkSharedTerminals(terminal);
    const gitSession = hasGit ? new GitSession(host, next) : undefined;
    gitRef.current = gitSession;
    setGit(gitSession);
    const githubSession =
      gitSession &&
      new GithubSession(
        host,
        workspace.rootPath,
        () => gitStore.getState().info?.branch ?? undefined,
        () => gitSession.refresh(),
      );
    const agents = new AgentUI(host, next, () => terminalRef.current);
    agentRef.current = agents;
    setAgentUI(agents);
    const missionUi = hasMissions
      ? new MissionUI(host, next, () => agentRef.current)
      : undefined;
    setMissions(missionUi);
    missionRef.current = missionUi;

    return () => {
      stop();
      stopCodeshare();
      stopSharedTerminals();
      stopTasks?.();
      stopHealth?.();
      stopIntelligence?.();
      stopTimeline();
      stopDashboard();
      stopAudit?.();
      stopArena();
      stopScoreboard();
      githubSession?.dispose();
      gitSession?.dispose();
      gitRef.current = undefined;
      missionUi?.dispose();
      missionRef.current = undefined;
      agents.dispose();
      agentRef.current = undefined;
      terminal.dispose();
      terminalRef.current = undefined;
      stopPaletteFiles();
      searchSession.dispose();
      searchRef.current = undefined;
      languageClient?.dispose();
      next.dispose();
      sessionRef.current = undefined;
    };
  }, [
    host,
    workspace,
    hello.os,
    hasGit,
    hasMissions,
    hasLsp,
    hasTasks,
    hasHealth,
    hasIndex,
    hasAudit,
  ]);

  const openServer = useCallback((id: string) => {
    setActiveView("remote");
    setCollapsed(false);
    if (sessionRef.current) sessionRef.current.openServer(id);
    else setStandaloneServer(id);
  }, []);
  useEffect(() => {
    if (remote?.reveal) openServer(remote.reveal);
  }, [remote?.reveal, openServer]);
  const attachRemote = useCallback(
    async (profile: ServerProfile, connectionId: string, directory: string) => {
      if (
        !remote ||
        (sessionRef.current && !(await sessionRef.current.leave()))
      )
        return;
      const info = await remote.local.host.call("servers.attach", {
        connectionId,
        directory: directory.trim() || undefined,
      });
      await remote.openRemote(info, {
        profile,
        connectionId,
        directory: info.directory,
      });
    },
    [remote],
  );
  useEffect(() => {
    if (!remote) return;
    const stops = [
      registerCommand({
        id: "view.showRemote",
        title: "Show Remote Servers",
        category: "View",
        when: () => hasRemote,
        run: () => {
          setActiveView("remote");
          setCollapsed(false);
        },
      }),
      registerCommand({
        id: "remote.connect",
        title: "Connect to SSH Server",
        category: "Remote",
        when: () => hasRemote,
        run: async () => {
          const profile = await remote.local.choose();
          if (profile) {
            openServer(profile.id);
            await remote.local.connect(profile);
          }
        },
      }),
      registerCommand({
        id: "remote.openTerminal",
        title: "Open Remote Terminal",
        category: "Remote",
        when: () => hasRemote,
        run: async () => {
          const profile = await remote.local.choose();
          if (!profile) return;
          const state = remoteStore.getState().states[profile.id];
          const id =
            state?.state === "connected"
              ? state.connectionId
              : await remote.local.connect(profile);
          if (id)
            await remote.local.guard(profile.id, () =>
              remote.local.terminals.open(
                id,
                `${profile.options.name}: shell`,
                profile.options.defaultDir ?? undefined,
              ),
            );
        },
      }),
      registerCommand({
        id: "remote.workLocally",
        title: "Work Locally (Keep Remote Workspace)",
        category: "Remote",
        when: () => !!remote.attached,
        run: () => remote.workLocally(),
      }),
      registerCommand({
        id: "remote.resume",
        title: "Return to Remote Workspace",
        category: "Remote",
        when: () => remote.background?.state === "attached",
        run: async () => {
          if (!sessionRef.current || (await sessionRef.current.leave()))
            await remote.resumeRemote();
        },
      }),
      registerCommand({
        id: "remote.closeRemote",
        title: "Close Remote Connection",
        category: "Remote",
        when: () => !!remote.attached || !!remote.background,
        run: () => remote.returnLocal(),
      }),
      registerCommand({
        id: "remote.showServer",
        title: "Show Server",
        category: "Remote",
        when: () => !!remote.attached,
        run: () => remote.returnLocal(remote.attached?.profile.id),
      }),
    ];
    return () => stops.forEach((stop) => stop());
  }, [remote, hasRemote, openServer]);
  useLayoutEffect(registerPalette, []);
  useEffect(() => {
    if (!hasExtensions) return;
    const stopCatalog = connectExtensions(host);
    const stopCommands = registerContributedCommands(
      host,
      () => sessionRef.current,
      () => agentRef.current,
    );
    return () => {
      stopCommands();
      stopCatalog();
    };
  }, [host, hasExtensions]);
  useLayoutEffect(
    () => registerTerminalCommands(() => terminalRef.current),
    [],
  );

  const openFile = useCallback((path: string) => {
    setDismissed(null);
    sessionRef.current?.open(path);
  }, []);
  const diskChange = useCallback((changes: FsChange[]) => {
    searchRef.current?.invalidate(changes);
    gitRef.current?.diskChanged();
    return sessionRef.current?.diskChanged(changes);
  }, []);
  const movePath = useCallback(
    async (from: string, to: string) => {
      if (sessionRef.current) await sessionRef.current.movePath(from, to);
      else await host.call("fs.rename", { from, to });
    },
    [host],
  );
  const deletedPath = useCallback(
    (path: string) => sessionRef.current?.deletedPath(path),
    [],
  );

  const layout = useRef({ width, collapsed });
  useEffect(() => {
    layout.current.width = savedWidth;
    setWidth(savedWidth);
  }, [savedWidth]);
  useEffect(() => {
    layout.current.collapsed = savedCollapsed;
    setCollapsed(savedCollapsed);
  }, [savedCollapsed]);
  const busy = useRef(false);
  const timers = useRef(new Map<string, number>());
  const queues = useRef(
    new Map<string, { value: number | boolean; chain: Promise<void> }>(),
  );
  const drag = useRef<{ x: number; width: number } | null>(null);
  const pendingWidth = useRef(260);

  const flush = useCallback((key: string) => {
    if (!timers.current.has(key)) return;
    window.clearTimeout(timers.current.get(key));
    timers.current.delete(key);
    const slot = queues.current.get(key);
    if (!slot) return;
    const value = slot.value;
    slot.chain = slot.chain
      .then(async () => {
        if (key === WIDTH && typeof value === "number")
          await setSetting(WIDTH, value);
        if (key === "layout.chatSidebarWidth" && typeof value === "number")
          await setSetting("layout.chatSidebarWidth", value);
        if (key === COLLAPSED && typeof value === "boolean")
          await setSetting(COLLAPSED, value);
      })
      .catch(showError);
  }, []);

  const save = useCallback(
    (key: string, value: number | boolean) => {
      window.clearTimeout(timers.current.get(key));
      const chain = queues.current.get(key)?.chain ?? Promise.resolve();
      queues.current.set(key, { value, chain });
      timers.current.set(
        key,
        window.setTimeout(() => flush(key), 300),
      );
    },
    [flush],
  );

  useEffect(() => {
    const flushAll = () => {
      for (const key of timers.current.keys()) flush(key);
    };
    window.addEventListener("pagehide", flushAll);
    return () => {
      window.removeEventListener("pagehide", flushAll);
      flushAll();
    };
  }, [flush]);

  const openWorkspace = useCallback(
    async (path: string) => {
      if (busy.current)
        throw new HostError(
          "unavailable",
          "Another workspace operation is in progress",
        );
      busy.current = true;
      try {
        const workspace = await host.call("workspace.open", { path });
        const current = sessionRef.current;
        if (current?.workspace.id === workspace.id) return true;
        if (current && !(await current.leave())) return false;
        await loadWorkspaceSettings(workspace.id);
        workspaceStore.setState({ workspace, selectedPath: null });
        await host
          .call("settings.set", {
            scope: SCOPE,
            key: LAST,
            value: workspace.id,
          })
          .catch(showError);
        return true;
      } finally {
        busy.current = false;
      }
    },
    [host],
  );
  useEffect(() => {
    if (!usageSession) return;
    if (workspace?.id === usageSession.workspaceId) {
      if (
        (usageSession.kind === "session" && !agentUI) ||
        (usageSession.kind === "mission" && !missions)
      )
        return;
      setUsageSession(undefined);
      if (usageSession.kind === "mission") missions?.open(usageSession.id);
      else void agentUI?.select(usageSession.id).catch(showError);
      return;
    }
    let active = true;
    void host
      .call("workspace.recent", { limit: 200 })
      .then(async ({ workspaces }) => {
        if (!active) return;
        const target = workspaces.find(
          (entry) => entry.id === usageSession.workspaceId,
        );
        if (!target || target.missing)
          throw Error("The session’s workspace is unavailable");
        if (!(await openWorkspace(target.rootPath)) && active)
          setUsageSession(undefined);
      })
      .catch((error: unknown) => {
        if (active) {
          setUsageSession(undefined);
          showError(error);
        }
      });
    return () => {
      active = false;
    };
  }, [usageSession, workspace, agentUI, missions, host, openWorkspace]);

  const dismiss = useCallback(() => setModal(false), []);

  useLayoutEffect(() => {
    function showSidebar(
      next:
        | "explorer"
        | "search"
        | "intelligence"
        | "git"
        | "agents"
        | "missions"
        | "stack",
    ) {
      setActiveView(next);
      if (layout.current.collapsed) {
        layout.current.collapsed = false;
        setCollapsed(false);
        save(COLLAPSED, false);
      }
    }
    const utility = (
      kind: "theme-studio" | "stats-card" | "workflows" | "devin",
    ) => {
      if (sessionRef.current) sessionRef.current.openUtility(kind);
      else {
        setStandaloneSettings(false);
        setStandaloneStack(false);
        setStandaloneUtility(kind);
      }
    };
    const views = [
      "explorer",
      "search",
      "intelligence",
      "git",
      "agents",
      "missions",
      "stack",
      "remote",
    ] as const;
    const savedLayouts = () => {
      const workspace = workspaceStore.getState().workspace;
      return workspace
        ? {
            workspace,
            layouts: readLayouts(
              latestWorkspaceState(host, workspace.id) ?? workspace.state,
            ),
          }
        : undefined;
    };
    const chooseLayout = (placeholder: string) => {
      const names = Object.keys(savedLayouts()?.layouts ?? {});
      return pick({
        placeholder,
        items: names.map((name) => ({ id: name, label: name, value: name })),
      });
    };
    const dispose = [
      registerCommand({
        id: "layout.save",
        title: "Save Layout…",
        category: "View",
        when: () =>
          !!workspaceStore.getState().workspace &&
          getSetting("layout.mode") !== "chat",
        async run() {
          const saved = savedLayouts();
          if (!saved) return;
          const names = Object.keys(saved.layouts);
          const name = await pick({
            placeholder: "Name the layout of this workspace",
            items: [],
            provide: (query) => {
              const typed = query.trim();
              return Promise.resolve([
                ...(typed && !names.includes(typed)
                  ? [
                      {
                        id: `new:${typed}`,
                        label: `Save as “${typed}”`,
                        value: typed,
                      },
                    ]
                  : []),
                ...names
                  .filter((item) =>
                    item.toLowerCase().includes(typed.toLowerCase()),
                  )
                  .map((item) => ({
                    id: item,
                    label: item,
                    description: "Replace",
                    value: item,
                  })),
              ]);
            },
          });
          if (!name) return;
          const current: SavedLayout = {
            sidebarWidth: layout.current.width,
            sidebarCollapsed: layout.current.collapsed,
            agentPanelWidth: getSetting("layout.agentPanelWidth"),
            agentPanelVisible: getSetting("layout.agentPanelVisible"),
            sidebarView: viewRef.current,
            terminalVisible: terminalStore.getState().visible,
            bottomPanel: lspStore.getState().panel,
          };
          updateWorkspaceState(
            host,
            saved.workspace,
            LAYOUTS_KEY,
            withLayout(saved.layouts, name, current),
          );
          showToast(`Saved layout “${name}”.`);
        },
      }),
      registerCommand({
        id: "layout.apply",
        title: "Apply Saved Layout…",
        category: "View",
        when: () =>
          Object.keys(savedLayouts()?.layouts ?? {}).length > 0 &&
          getSetting("layout.mode") !== "chat",
        async run() {
          const name = await chooseLayout("Apply a saved layout");
          const item = name && savedLayouts()?.layouts[name];
          if (!item) return;
          pendingWidth.current = item.sidebarWidth;
          await runCommand("view.resizeSidebar");
          layout.current.collapsed = item.sidebarCollapsed;
          setCollapsed(item.sidebarCollapsed);
          save(COLLAPSED, item.sidebarCollapsed);
          const view = views.find((known) => known === item.sidebarView);
          if (view) setActiveView(view);
          await setSetting("layout.agentPanelWidth", item.agentPanelWidth);
          await setSetting("layout.agentPanelVisible", item.agentPanelVisible);
          terminalRef.current?.show(item.terminalVisible);
          lspStore.setState({ panel: item.bottomPanel });
        },
      }),
      registerCommand({
        id: "layout.delete",
        title: "Delete Saved Layout…",
        category: "View",
        when: () => Object.keys(savedLayouts()?.layouts ?? {}).length > 0,
        async run() {
          const name = await chooseLayout("Delete a saved layout");
          const saved = savedLayouts();
          if (!name || !saved) return;
          updateWorkspaceState(
            host,
            saved.workspace,
            LAYOUTS_KEY,
            withoutLayout(saved.layouts, name),
          );
          showToast(`Deleted layout “${name}”.`);
        },
      }),
      registerCommand({
        id: "view.switchLayout",
        title: "Switch Layout",
        category: "View",
        async run() {
          const next = getSetting("layout.mode") === "chat" ? "ide" : "chat";
          await setSetting("layout.mode", next);
          setActiveView(next === "chat" ? "agents" : "explorer");
        },
      }),
      registerCommand({
        id: "workspace.switch",
        title: "Switch Workspace",
        category: "Workspace",
        async run() {
          const { workspaces } = await host.call("workspace.recent", {});
          const path = await pick({
            placeholder: "Switch workspace",
            items: [
              ...workspaces
                .filter(({ missing }) => !missing)
                .map(({ id, name, rootPath }) => ({
                  id,
                  label: name,
                  description: rootPath,
                  value: rootPath,
                })),
              { id: "open", label: "Open Folder…", value: "" },
            ],
          });
          if (path === "") await runCommand("workspace.openFolder");
          else if (path !== undefined) await openWorkspace(path);
        },
      }),
      registerCommand({
        id: "workflows.open",
        title: "Open Workflows",
        category: "Workflows",
        run: () => utility("workflows"),
      }),
      registerCommand({
        id: "devin.open",
        title: "Open Devin Cloud",
        category: "Devin",
        when: () => hasDevin,
        run: () => utility("devin"),
      }),
      registerCommand({
        id: "themes.openStudio",
        title: "Open Theme Studio",
        category: "Themes",
        run: () => utility("theme-studio"),
      }),
      registerCommand({
        id: "stats.openCard",
        title: "My Viscosity Card",
        category: "Stats",
        run: () => utility("stats-card"),
      }),

      registerCommand({
        id: "view.showStack",
        title: "Show Subscription Stack",
        category: "View",
        when: () => hasStack,
        run: () => {
          if (sessionRef.current) {
            sessionRef.current.openStack();
            showSidebar("stack");
          } else {
            setStandaloneSettings(false);
            setStandaloneStack(true);
            setStandaloneUtility(undefined);
          }
        },
      }),

      registerCommand({
        id: "view.showSourceControl",
        title: "Show Source Control",
        category: "View",
        when: () => !!gitRef.current,
        run: () => showSidebar("git"),
      }),
      registerCommand({
        id: "view.showMissions",
        title: "Show Missions",
        category: "View",
        when: () => !!missionRef.current,
        run: () => showSidebar("missions"),
      }),
      registerCommand({
        id: "view.showAgents",
        title: "Show Agents",
        category: "View",
        when: () => !!agentRef.current || getSetting("layout.mode") === "chat",
        run: () => {
          showSidebar("agents");
          if (chat && workbench.maximized) setDismissed(workbenchContent);
        },
      }),
      registerCommand({
        id: "view.toggleAgentPanel",
        title: "Toggle Agent Panel",
        category: "View",
        when: () => !!agentRef.current && !chat,
        run: () =>
          setSetting(
            "layout.agentPanelVisible",
            !getSetting("layout.agentPanelVisible"),
          ).catch(showError),
      }),
      registerCommand({
        id: "agents.newChat",
        title: "New Chat",
        category: "Agents",
        when: () => !!agentRef.current,
        async run() {
          if (chat && workbench.maximized) setDismissed(workbenchContent);
          await agentRef.current?.create().catch(showError);
        },
      }),
      ...(["allow", "deny"] as const).map((decision) =>
        registerCommand({
          id: `agents.${decision}Permission`,
          title: decision === "allow" ? "Allow Permission" : "Deny Permission",
          category: "Agents",
          when: () =>
            getContext("agentPanelFocus") &&
            agentStore.getState().selected?.status === "awaitingPermission",
          run: () => agentRef.current?.respondActive(decision).catch(showError),
        }),
      ),

      registerCommand({
        id: "appearance.toggleFemboyMode",
        title: "Toggle Femboy Mode",
        category: "Appearance",
        run: () => toggleFemboyMode().catch(showError),
      }),
      registerCommand({
        id: "settings.open",
        title: "Open Settings",
        category: "Settings",
        run() {
          if (sessionRef.current) sessionRef.current.openSettings();
          else {
            setStandaloneStack(false);
            setStandaloneSettings(true);
            setStandaloneUtility(undefined);
          }
        },
      }),
      registerCommand({
        id: "settings.close",
        title: "Close Settings",
        category: "Settings",
        hidden: true,
        run: () => setStandaloneSettings(false),
      }),

      registerCommand({
        id: "view.showExplorer",
        title: "Show Explorer",
        category: "View",
        when: () => !!workspaceStore.getState().workspace,
        run: () => showSidebar("explorer"),
      }),
      registerCommand({
        id: "view.showIntelligence",
        title: "Show Project Intelligence",
        category: "View",
        when: () => !!sessionRef.current?.indexAvailable,
        run: () => showSidebar("intelligence"),
      }),
      registerCommand({
        id: "search.focus",
        title: "Focus Search",
        category: "Search",
        when: () => !!searchRef.current,
        run() {
          showSidebar("search");
          const selection = sessionRef.current?.singleLineSelection();
          setSearchFocus((previous) => ({ id: previous.id + 1, selection }));
        },
      }),
      registerCommand({
        id: "search.nextResult",
        title: "Next Result",
        category: "Search",
        when: () => !!searchRef.current,
        run: () => searchRef.current?.step(1),
      }),
      registerCommand({
        id: "search.previousResult",
        title: "Previous Result",
        category: "Search",
        when: () => !!searchRef.current,
        run: () => searchRef.current?.step(-1),
      }),
      registerCommand({
        id: "workspace.quickOpen",
        title: "Quick Open",
        category: "Workspace",
        when: () => !!searchRef.current,
        run: () => searchRef.current?.quickOpen().catch(showError),
      }),

      registerCommand({
        id: "view.toggleSidebar",
        when: () =>
          !!workspaceStore.getState().workspace ||
          getSetting("layout.mode") === "chat",
        title: "Toggle Sidebar",
        category: "View",
        run() {
          layout.current.collapsed = !layout.current.collapsed;
          setCollapsed(layout.current.collapsed);
          save(COLLAPSED, layout.current.collapsed);
        },
      }),
      registerCommand({
        id: "view.resizeSidebar",
        hidden: true,
        title: "Resize Sidebar",
        category: "View",
        run() {
          const chatLayout = getSetting("layout.mode") === "chat";
          layout.current.width = chatLayout
            ? Math.max(220, Math.min(420, Math.round(pendingWidth.current)))
            : clamp(pendingWidth.current);
          setWidth(layout.current.width);
          save(
            chatLayout ? "layout.chatSidebarWidth" : WIDTH,
            layout.current.width,
          );
        },
      }),
      registerCommand({
        id: "workspace.openFolder",
        title: "Open Folder",
        category: "Workspace",
        when: () => !modal && !busy.current,
        async run() {
          if (host.kind === "ws") {
            setModal(true);
            return;
          }
          busy.current = true;
          let path;
          try {
            path = await pickFolder({ directory: true });
          } catch (error) {
            showError(error);
          } finally {
            busy.current = false;
          }
          if (typeof path === "string")
            await openWorkspace(path).catch(showError);
        },
      }),
      registerCommand({
        id: "workspace.close",
        title: "Close Workspace",
        category: "Workspace",
        when: () => !!workspaceStore.getState().workspace && !busy.current,
        async run() {
          busy.current = true;
          try {
            if (sessionRef.current && !(await sessionRef.current.leave()))
              return;
            await host.call("settings.remove", { scope: SCOPE, key: LAST });
            await loadWorkspaceSettings(null);
            workspaceStore.setState({ workspace: null, selectedPath: null });
          } catch (error) {
            showError(error);
          } finally {
            busy.current = false;
          }
        },
      }),
      installKeybindings(),
    ];
    return () => dispose.forEach((stop) => stop());
  }, [
    host,
    modal,
    openWorkspace,
    save,
    hasStack,
    hasDevin,
    chat,
    workbench.maximized,
    workbenchContent,
  ]);

  useLayoutEffect(() => {
    if (!chat) return;
    const toggle = registerCommand({
      id: "view.toggleWorkbench",
      title: "Toggle Workbench",
      category: "View",
      allowInTerminal: true,
      when: () => !!workbenchContent,
      run: () => setDismissed(workbench.visible ? workbenchContent : null),
    });
    const maximize = registerCommand({
      id: "view.toggleWorkbenchMaximized",
      title: "Maximize or Restore Workbench",
      category: "View",
      when: () => workbench.visible,
      run: () => {
        setNarrowRestored(
          workbench.maximized && viewport < 1100 ? workbenchContent : undefined,
        );
        return setSetting(
          "layout.workbenchMaximized",
          !workbench.maximized,
        ).catch(showError);
      },
    });
    return () => {
      toggle();
      maximize();
    };
  }, [
    chat,
    workbenchContent,
    workbench.visible,
    workbench.maximized,
    viewport,
  ]);

  useEffect(() => {
    if (!chat || !dismissed) return;
    const editor = editorStore.subscribe((state, previous) => {
      if (state.layout !== previous.layout) setDismissed(null);
    });
    const terminal = terminalStore.subscribe((state, previous) => {
      if (state.visible && !previous.visible) setDismissed(null);
    });
    return () => {
      editor();
      terminal();
    };
  }, [chat, dismissed]);

  const openRecent = useCallback(
    async (path: string) => {
      await openWorkspace(path).catch(showError);
    },
    [openWorkspace],
  );

  function resize(next: number) {
    pendingWidth.current = next;
    void runCommand("view.resizeSidebar");
  }
  function startDrag(event: PointerEvent<HTMLDivElement>) {
    if (event.button !== 0) return;
    drag.current = { x: event.clientX, width: layout.current.width };
    document.documentElement.classList.add("vc-resizing");
    event.currentTarget.setPointerCapture(event.pointerId);
  }
  function moveDrag(event: PointerEvent<HTMLDivElement>) {
    if (drag.current)
      resize(drag.current.width + event.clientX - drag.current.x);
  }

  const summary = remote?.attached
    ? `remote · ${hello.hostname} · ${hello.os} ${hello.arch}`
    : host.kind === "tauri"
      ? `local · ${hello.os} ${hello.arch}`
      : `ws · ${hello.hostname}`;

  const sidebarVisible =
    chat || !!workspace || (hasRemote && activeView === "remote");
  const sidebarShown = sidebarVisible && !collapsed;
  // The title bar's left segment continues the sidebar column(s) beneath it.
  const titleBarLeft = chat
    ? sidebarShown
      ? "calc(var(--sidebar-width) + 4px)"
      : "var(--vc-rail-w)"
    : sidebarShown
      ? "calc(var(--vc-rail-w) + var(--sidebar-width) + var(--vc-space-2))"
      : "var(--vc-rail-w)";
  return (
    <div
      className={styles.window}
      style={
        {
          "--sidebar-width": `${width}px`,
          "--titlebar-left": titleBarLeft,
        } as CSSProperties
      }
    >
      <TitleBar
        sidebarCollapsed={collapsed || !sidebarVisible}
        sidebarAvailable={sidebarVisible}
      />
      <div
        className={styles.shell}
        data-collapsed={collapsed || !sidebarVisible}
        data-agent={!!workspace && agentVisible}
        data-layout={chat ? "chat" : "ide"}
        data-workbench={chat && workbench.visible}
        data-maximized={chat && workbench.maximized}
        style={
          {
            "--sidebar-width": `${width}px`,
            "--agent-width": `${agentWidth}px`,
            "--workbench-width": `${workbenchWidth}px`,
          } as CSSProperties
        }
      >
        {!chat && (
          <nav className={styles.rail} aria-label="Activity">
            <IconButton
              className={styles.railButton}
              label="Projects"
              onClick={() => void runCommand("workspace.switch")}
            >
              <FolderOpen size={18} />
            </IconButton>
            <IconButton
              className={styles.railButton}
              label="Explorer"
              aria-pressed={
                !!workspace && !collapsed && activeView === "explorer"
              }
              disabled={!workspace}
              onClick={() =>
                void runCommand(
                  activeView === "explorer"
                    ? "view.toggleSidebar"
                    : "view.showExplorer",
                )
              }
            >
              <Files size={18} />
            </IconButton>
            <IconButton
              className={styles.railButton}
              label="Search"
              disabled={!workspace}
              aria-pressed={
                !!workspace && !collapsed && activeView === "search"
              }
              onClick={() =>
                void runCommand(
                  activeView === "search" && !collapsed
                    ? "view.toggleSidebar"
                    : "search.focus",
                )
              }
            >
              <Search size={18} />
            </IconButton>
            {hasIndex && (
              <IconButton
                label="Project Intelligence"
                className={styles.railButton}
                disabled={!workspace}
                aria-pressed={
                  !!workspace && !collapsed && activeView === "intelligence"
                }
                onClick={() =>
                  void runCommand(
                    activeView === "intelligence" && !collapsed
                      ? "view.toggleSidebar"
                      : "view.showIntelligence",
                  )
                }
              >
                <Network size={18} />
              </IconButton>
            )}
            {hasGit && (
              <IconButton
                className={styles.railButton}
                label="Source Control"
                disabled={!workspace}
                aria-pressed={!!workspace && !collapsed && activeView === "git"}
                onClick={() =>
                  void runCommand(
                    activeView === "git" && !collapsed
                      ? "view.toggleSidebar"
                      : "view.showSourceControl",
                  )
                }
              >
                <GitBranch size={18} />
                {gitCount > 0 && (
                  <span
                    className={styles.railBadge}
                    aria-label={`${gitCount} changed files`}
                  >
                    {gitCount}
                  </span>
                )}
              </IconButton>
            )}
            <IconButton
              className={styles.railButton}
              label="Agents"
              disabled={!workspace}
              aria-pressed={
                !!workspace && !collapsed && activeView === "agents"
              }
              onClick={() =>
                void runCommand(
                  activeView === "agents" && !collapsed
                    ? "view.toggleSidebar"
                    : "view.showAgents",
                )
              }
            >
              <Bot size={18} />
            </IconButton>
            {hasMissions && (
              <IconButton
                className={styles.railButton}
                label="Missions"
                disabled={!workspace}
                aria-pressed={
                  !!workspace && !collapsed && activeView === "missions"
                }
                onClick={() =>
                  void runCommand(
                    activeView === "missions" && !collapsed
                      ? "view.toggleSidebar"
                      : "view.showMissions",
                  )
                }
              >
                <Workflow size={18} />
              </IconButton>
            )}
            <IconButton
              className={styles.railButton}
              label="Workflows"
              onClick={() => void runCommand("workflows.open")}
            >
              <ListChecks size={18} />
            </IconButton>
            <IconButton
              className={styles.railButton}
              label="Agents Dashboard"
              disabled={!workspace}
              onClick={() => void runCommand("dashboard.open")}
            >
              <LayoutDashboard size={18} />
            </IconButton>
            {hasStack && (
              <IconButton
                className={styles.railButton}
                label="Subscription Stack"
                aria-pressed={
                  (!!workspace && !collapsed && activeView === "stack") ||
                  (!workspace && standaloneStack)
                }
                onClick={() => void runCommand("view.showStack")}
              >
                <Layers size={18} />
              </IconButton>
            )}
            {hasRemote && (
              <IconButton
                className={styles.railButton}
                label="Remote Servers"
                aria-pressed={!collapsed && activeView === "remote"}
                onClick={() => void runCommand("view.showRemote")}
              >
                <Server size={18} />
              </IconButton>
            )}
            <IconButton
              className={styles.railButton}
              label="Settings"
              onClick={() => void runCommand("settings.open")}
            >
              <Settings size={18} />
            </IconButton>
          </nav>
        )}
        {sidebarVisible && (
          <aside
            className={styles.sidebar}
            aria-label={
              activeView === "remote"
                ? "Remote Servers"
                : activeView === "explorer"
                  ? "Explorer"
                  : activeView === "agents"
                    ? "Agents"
                    : activeView === "git"
                      ? "Source Control"
                      : activeView === "missions"
                        ? "Missions"
                        : activeView === "stack"
                          ? "Subscription Stack"
                          : "Search"
            }
            hidden={!chat && collapsed}
          >
            {chat && (
              <ChatNav
                collapsed={collapsed}
                view={activeView}
                workspace={!!workspace}
                hasIndex={hasIndex}
                hasGit={hasGit}
                hasMissions={hasMissions}
                hasStack={hasStack}
                hasRemote={hasRemote}
                count={gitCount}
              />
            )}
            {(!chat || !collapsed) && (
              <div
                className={
                  chat ? styles.chatSidebarContent : styles.sidebarContent
                }
              >
                {hasRemote && remote && (
                  <div
                    className={styles.sidebarView}
                    hidden={activeView !== "remote"}
                  >
                    <RemoteSidebar ui={remote.local} open={openServer} />
                  </div>
                )}
                {workspace && (
                  <div
                    hidden={activeView !== "explorer"}
                    className={styles.sidebarView}
                  >
                    <Explorer
                      key={workspace.id}
                      workspace={workspace}
                      host={host}
                      os={hello.os}
                      openFile={openFile}
                      diskChange={diskChange}
                      movePath={movePath}
                      deletedPath={deletedPath}
                    />
                  </div>
                )}
                {workspace && session && hasIndex && (
                  <div
                    className={styles.sidebarView}
                    hidden={activeView !== "intelligence"}
                  >
                    <IntelligenceSidebar editor={session} />
                  </div>
                )}
                {workspace && search && (
                  <div
                    hidden={activeView !== "search"}
                    className={styles.sidebarView}
                  >
                    <SearchView
                      key={workspace.id}
                      session={search}
                      focus={searchFocus}
                    />
                  </div>
                )}
                {workspace && git && (
                  <div
                    hidden={activeView !== "git"}
                    className={styles.sidebarView}
                  >
                    <GitView
                      key={workspace.id}
                      session={git}
                      editor={session}
                    />
                  </div>
                )}
                {workspace && agentUI && (
                  <div
                    hidden={activeView !== "agents"}
                    className={styles.sidebarView}
                  >
                    <AgentSidebar key={workspace.id} ui={agentUI} chat={chat} />
                  </div>
                )}
                {workspace && missions && (
                  <div
                    hidden={activeView !== "missions"}
                    className={styles.sidebarView}
                  >
                    <MissionSidebar key={workspace.id} ui={missions} />
                  </div>
                )}
                {workspace && stack && (
                  <div
                    hidden={activeView !== "stack"}
                    className={styles.sidebarView}
                  >
                    <StackSidebar />
                  </div>
                )}
              </div>
            )}
            {chat && !collapsed && <ChatFooter workspace={workspace?.name} />}
          </aside>
        )}
        {sidebarVisible && !collapsed && (
          <div
            className={styles.splitter}
            role="separator"
            aria-label="Resize sidebar"
            aria-orientation="vertical"
            aria-valuenow={width}
            aria-valuemin={180}
            aria-valuemax={520}
            tabIndex={0}
            onPointerDown={startDrag}
            onPointerMove={moveDrag}
            onLostPointerCapture={() => {
              drag.current = null;
              document.documentElement.classList.remove("vc-resizing");
            }}
            onKeyDown={(event) => {
              const target = {
                ArrowLeft: width - 10,
                ArrowRight: width + 10,
                Home: chat ? 220 : 180,
                End: chat ? 420 : 520,
              }[event.key];
              if (target !== undefined) {
                event.preventDefault();
                resize(target);
              }
            }}
          />
        )}
        {chat && workbench.visible && !workbench.maximized && (
          <div
            className={styles.workbenchSplitter}
            role="separator"
            tabIndex={0}
            aria-label="Resize workbench"
            aria-orientation="vertical"
            onPointerDown={(event) => {
              if (event.button !== 0) return;
              workbenchDrag.current = {
                x: event.clientX,
                width: workbenchWidth,
                target: workbenchWidth,
              };
              document.documentElement.classList.add("vc-resizing");
              event.currentTarget.setPointerCapture(event.pointerId);
            }}
            onPointerMove={(event) => {
              const drag = workbenchDrag.current;
              if (!drag) return;
              drag.target = workbenchPixels(
                ((drag.width + drag.x - event.clientX) / viewport) * 100,
                viewport,
              );
              setDragWidth(drag.target);
            }}
            onLostPointerCapture={() => {
              if (workbenchDrag.current)
                void setSetting(
                  "layout.workbenchWidth",
                  Math.round((workbenchDrag.current.target / viewport) * 100),
                ).catch(showError);
              workbenchDrag.current = undefined;
              document.documentElement.classList.remove("vc-resizing");
              setDragWidth(undefined);
            }}
            onKeyDown={(event) => {
              const next =
                event.key === "ArrowLeft"
                  ? workbenchWidth + 16
                  : event.key === "ArrowRight"
                    ? workbenchWidth - 16
                    : undefined;
              if (next === undefined) return;
              event.preventDefault();
              void setSetting(
                "layout.workbenchWidth",
                Math.round(
                  (workbenchPixels((next / viewport) * 100, viewport) /
                    viewport) *
                    100,
                ),
              ).catch(showError);
            }}
          />
        )}
        <main
          className={styles.main}
          hidden={chat && !workbench.visible}
          aria-label={chat ? "Workbench" : undefined}
          data-editor={
            !!workspace ||
            standaloneSettings ||
            !!standaloneServer ||
            showRemoteTerminals
          }
        >
          {chat && workbench.visible && (
            <div className={styles.workbenchControls}>
              <IconButton
                label={
                  workbench.maximized
                    ? "Restore workbench"
                    : "Maximize workbench"
                }
                onClick={() => void runCommand("view.toggleWorkbenchMaximized")}
              >
                {workbench.maximized ? (
                  <Minimize2 size={15} />
                ) : (
                  <Maximize2 size={15} />
                )}
              </IconButton>
              <IconButton
                label="Close workbench"
                onClick={() => void runCommand("view.toggleWorkbench")}
              >
                <X size={15} />
              </IconButton>
            </div>
          )}
          {workspace ? (
            <div className={styles.workspaceMain}>
              <div className={styles.editorArea}>
                {session ? (
                  <EditorArea
                    session={session}
                    missions={missions}
                    agents={agentUI}
                    stack={stack}
                    remote={remote}
                    attachRemote={attachRemote}
                  />
                ) : (
                  <EmptyEditor />
                )}
              </div>
              {!showRemoteTerminals && terminalMounted && terminalSession && (
                <Suspense fallback={null}>
                  <TerminalPanel
                    key={workspace.id}
                    session={terminalSession}
                    extraTabs={hasLsp}
                    otherPanel={!!auxiliaryPanel}
                  />
                </Suspense>
              )}
              {session && hasLsp && auxiliaryPanel && (
                <ProblemsOutput session={session} terminal={terminalSession} />
              )}
            </div>
          ) : hasRemote && remote && activeView === "remote" ? (
            <div className={styles.workspaceMain}>
              {standaloneServer && (
                <ServerView
                  id={standaloneServer}
                  navigation={remote}
                  attach={attachRemote}
                  close={() => setStandaloneServer(undefined)}
                />
              )}
            </div>
          ) : standaloneUtility === "workflows" ? (
            <WorkflowsPanel host={host} />
          ) : standaloneUtility === "devin" ? (
            <DevinPanel />
          ) : standaloneUtility === "theme-studio" ? (
            <ThemeStudio />
          ) : standaloneUtility === "stats-card" ? (
            <StatsCard host={host} />
          ) : standaloneStack && stack ? (
            <StackPanel ui={stack} />
          ) : standaloneSettings ? (
            <StandaloneSettings host={host} />
          ) : chat ? null : (
            <Welcome host={host} open={openRecent} />
          )}
          {showRemoteTerminals && remote && (
            <Suspense fallback={null}>
              <RemoteTerminalPanel session={remote.local.terminals} />
            </Suspense>
          )}
        </main>
        {chat && (
          <section
            className={styles.chatCenter}
            hidden={workbench.maximized}
            aria-label="Chat"
          >
            {workspace ? (
              agentUI && (
                <AgentPanel
                  ui={agentUI}
                  chat
                  server={remote?.attached?.profile.options.name}
                />
              )
            ) : (
              <Welcome host={host} open={openRecent} chat />
            )}
          </section>
        )}
        {!chat && workspace && agentUI && agentVisible && (
          <aside className={styles.agentSlot}>
            <div
              role="separator"
              aria-label="Resize agent panel"
              aria-orientation="vertical"
              aria-valuenow={agentWidth}
              aria-valuemin={320}
              aria-valuemax={760}
              className={styles.agentSplitter}
              onPointerDown={(event) => {
                if (event.button !== 0) return;
                agentDrag.current = { x: event.clientX, width: agentWidth };
                event.currentTarget.setPointerCapture(event.pointerId);
              }}
              onPointerMove={(event) => {
                const drag = agentDrag.current;
                if (!drag) return;
                const next = Math.max(
                  320,
                  Math.min(
                    760,
                    Math.round(drag.width + drag.x - event.clientX),
                  ),
                );
                agentWidthRef.current = next;
                setAgentWidth(next);
              }}
              onLostPointerCapture={() => {
                if (agentDrag.current)
                  void setSetting(
                    "layout.agentPanelWidth",
                    agentWidthRef.current,
                  ).catch(showError);
                agentDrag.current = null;
              }}
            />
            <AgentPanel
              ui={agentUI}
              server={remote?.attached?.profile.options.name}
            />
          </aside>
        )}
        <footer className={styles.status}>
          <div className={styles.statusWorkspace}>
            {remote?.attached && (
              <button
                type="button"
                className={remoteStyles.indicator}
                onClick={(event) =>
                  showMenu({ anchor: event.currentTarget }, [
                    { command: "remote.workLocally" },
                    { command: "remote.closeRemote" },
                    { command: "remote.showServer" },
                  ])
                }
              >
                ⇄ {remote.attached.profile.options.name}
              </button>
            )}
            {remote?.background && (
              <button
                type="button"
                className={remoteStyles.indicator}
                onClick={(event) =>
                  showMenu({ anchor: event.currentTarget }, [
                    { command: "remote.resume" },
                    { command: "remote.closeRemote" },
                  ])
                }
              >
                ⇄ {remote.background.target.profile.options.name} ·{" "}
                {remote.background.state === "attached"
                  ? "in background"
                  : remote.background.state}
              </button>
            )}
            <span>{workspace?.name}</span>
            {git && <GitBranchStatus />}
            {workspace && hasTasks && <EnvironmentStatus />}
            {workspace && hasHealth && <HealthStatus />}
          </div>
          <div>
            {workspace && session && <EditorStatus />}
            {session?.languageClient && (
              <LanguageStatus client={session.languageClient} />
            )}
            {workspace && agentUI && <AgentStatusBar />}
            <span>{summary}</span>
            <span>protocol v{hello.protocolVersion}</span>
          </div>
        </footer>
        {modal && <FolderDialog open={openWorkspace} dismiss={dismiss} />}
        {git && <GitBranchDialog session={git} />}
        {git && <PullRequestDialog />}
        <DialogHost />
        {hasRemote && <RemoteSecretPrompt />}
        <ShareHost host={host} />
        <NotificationHost host={host} open={setUsageSession} />
        {session && hasIndex && <FileDependencies editor={session} />}
        <QuickPickHost />
        <MenuHost />
        <TooltipHost />
        <ToastList />
      </div>
    </div>
  );
}
