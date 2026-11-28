import {
  Bot,
  ChevronLeft,
  ChevronRight,
  Files,
  FolderOpen,
  GitBranch,
  Layers,
  Network,
  Plus,
  Search,
  Server,
  Settings,
  Workflow,
} from "lucide-react";
import { IconButton } from "../../design/primitives/controls";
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

export function AppMark({ size }: { size: number }) {
  return (
    <svg
      aria-hidden="true"
      width={size}
      height={size}
      viewBox="112 112 288 288"
      className={styles.mark}
    >
      <path
        fill="currentColor"
        fillRule="evenodd"
        d="M256 112a144 144 0 1 0 0 288a144 144 0 1 0 0 -288ZM244 112h24v288h-24z"
      />
    </svg>
  );
}

export function Greeting() {
  const greeting = useText(greetingId(new Date().getHours()));
  return (
    <div className={styles.greeting}>
      <AppMark size={32} />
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
    <header className={styles.navHeader}>
      <div className={styles.brand}>
        <AppMark size={26} />
        {!collapsed && <strong>Viscosity Code</strong>}
        {!collapsed && (
          <IconButton
            label="Collapse sidebar"
            onClick={() => void runCommand("view.toggleSidebar")}
          >
            <ChevronLeft size={16} />
          </IconButton>
        )}
      </div>
      <button
        className={styles.newChat}
        type="button"
        title={newChat}
        aria-label={newChat}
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
      {collapsed && (
        <IconButton
          label="Expand sidebar"
          onClick={() => void runCommand("view.toggleSidebar")}
        >
          <ChevronRight size={16} />
        </IconButton>
      )}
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
