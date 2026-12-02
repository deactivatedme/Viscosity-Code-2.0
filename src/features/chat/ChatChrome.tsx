import {
  Bot,
  Files,
  FolderOpen,
  GitBranch,
  Layers,
  LayoutDashboard,
  ListChecks,
  Network,
  Plus,
  Search,
  Server,
  Settings,
  Workflow,
} from "lucide-react";
import { runCommand } from "../../shell/commands";
import { useShortcut } from "../../shell/keybindings";
import { useText } from "../voice/strings";
import { greetingId } from "./model";
import styles from "./chat.module.css";

export type ChatView =
  | "agents"
  | "explorer"
  | "search"
  | "intelligence"
  | "git"
  | "missions"
  | "stack"
  | "remote";
const views = [
  ["agents", Bot, "Chats", "view.showAgents"],
  ["explorer", Files, "Files", "view.showExplorer"],
  ["search", Search, "Search", "search.focus"],
  ["intelligence", Network, "Project Intelligence", "view.showIntelligence"],
  ["git", GitBranch, "Source Control", "view.showSourceControl"],
  ["missions", Workflow, "Missions", "view.showMissions"],
  ["stack", Layers, "Subscription Stack", "view.showStack"],
  ["remote", Server, "Remote Servers", "view.showRemote"],
] as const;

export function Greeting({ welcome = false }: { welcome?: boolean }) {
  const greeting = useText(greetingId(new Date().getHours()));
  return (
    <div className={styles.greeting} data-welcome={welcome}>
      <h1>{greeting}</h1>
    </div>
  );
}

export function ChatNav({
  collapsed,
  view,
  workspace,
  hasIndex,
  hasGit,
  hasMissions,
  hasStack,
  hasRemote,
  count,
}: {
  collapsed: boolean;
  view: ChatView;
  workspace?: boolean;
  hasGit: boolean;
  hasIndex: boolean;
  hasMissions: boolean;
  hasStack: boolean;
  hasRemote: boolean;
  count: number;
}) {
  const newChat = useText("chat.nav.newChat");
  const chats = useText("chat.nav.chats");
  const shortcut = useShortcut("agents.newChat");
  return (
    <header className={styles.navHeader} data-collapsed={collapsed}>
      <button
        className={styles.newChat}
        type="button"
        aria-label={newChat}
        data-tooltip={collapsed ? newChat : undefined}
        data-tooltip-keys={collapsed ? shortcut : undefined}
        disabled={!workspace}
        onClick={() => void runCommand("agents.newChat")}
      >
        <span>
          <Plus size={16} />
        </span>
        {!collapsed && (
          <>
            {newChat}
            {shortcut && <kbd>{shortcut}</kbd>}
          </>
        )}
      </button>
      {!collapsed && (
        <nav className={styles.nav} aria-label="Views">
          {views.map(([id, Icon, label, command]) => {
            if (
              (id === "intelligence" && !hasIndex) ||
              (id === "git" && !hasGit) ||
              (id === "missions" && !hasMissions) ||
              (id === "stack" && !hasStack) ||
              (id === "remote" && !hasRemote)
            )
              return null;
            return (
              <button
                key={id}
                type="button"
                aria-pressed={view === id}
                disabled={
                  !workspace && !["remote", "stack", "agents"].includes(id)
                }
                onClick={() => void runCommand(command)}
              >
                <Icon size={16} />
                <span>{id === "agents" ? chats : label}</span>
                {id === "git" && count > 0 && <small>{count}</small>}
              </button>
            );
          })}
          <button
            type="button"
            disabled={!workspace}
            onClick={() => void runCommand("dashboard.open")}
          >
            <LayoutDashboard size={16} />
            <span>Agents Dashboard</span>
          </button>
          <button
            type="button"
            onClick={() => void runCommand("workflows.open")}
          >
            <ListChecks size={16} />
            <span>Workflows</span>
          </button>
        </nav>
      )}
    </header>
  );
}

export function ChatFooter({ workspace }: { workspace?: string }) {
  return (
    <div className={styles.footer}>
      <button type="button" onClick={() => void runCommand("workspace.switch")}>
        <FolderOpen size={16} />
        <span>{workspace ?? "Open Folder"}</span>
      </button>
      <button type="button" onClick={() => void runCommand("settings.open")}>
        <Settings size={16} />
        <span>Settings</span>
      </button>
    </div>
  );
}
