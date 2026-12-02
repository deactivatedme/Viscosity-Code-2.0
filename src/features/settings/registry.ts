import { validWorkflows } from "../workflows/model";
import { validProfiles } from "../environments/model";
import { validCustomAgents } from "./acpSettings";
import type { JsonValue } from "../../protocol/generated/serde_json/JsonValue";
type Entry =
  | {
      type: "number";
      default: number;
      min: number;
      max: number;
      integer?: boolean;
    }
  | { type: "string"; default: string }
  | { type: "string[]"; default: readonly string[] }
  | { type: "json-array"; default: JsonValue[] }
  | { type: "json-object"; default: Record<string, string | null> }
  | { type: "json-map"; default: Record<string, JsonValue> }
  | { type: "boolean"; default: boolean }
  | { type: "enum"; default: string; enumValues: readonly string[] };

function setting<K extends string, E extends Entry>(
  key: K,
  title: string,
  description: string,
  entry: E,
) {
  const category =
    {
      lsp: "Editor",
      environments: "Environments",
      health: "Environments",
      index: "Project Intelligence",
      editor: "Editor",
      files: "Files",
      layout: "Layout",
      terminal: "Terminal",
      search: "Search",
      appearance: "Appearance",
      privacy: "Privacy",
      notifications: "Notifications",
      agents: "Agents",
      background: "Background",
      keybindings: "Keyboard Shortcuts",
      checkpoints: "Checkpoints",
      share: "Codeshare",
      orchestrator: "Agents",
      audit: "Privacy",
    }[key.split(".")[0]] ?? "General";
  return { key, title, description, category, ...entry };
}

/** Files guests cannot see. The host uses the same list when none is given. */
export const DEFAULT_HIDDEN_FROM_GUESTS = [
  ".git/**",
  ".env",
  ".env.*",
  "**/.env",
  "**/.env.*",
  "*.pem",
  "*.key",
  "*.p12",
  "*.pfx",
  "id_rsa*",
  "id_ed25519*",
  "**/.aws/**",
  "**/.ssh/**",
  "**/.npmrc",
  "**/.netrc",
  "**/secrets.*",
] as const;

export const registry = {
  "share.displayName": setting(
    "share.displayName",
    "Display name",
    "The name other participants see in Codeshare sessions.",
    { type: "string", default: "" },
  ),
  "share.relayUrl": setting(
    "share.relayUrl",
    "Relay URL",
    "A viscosity-relay you trust (ws:// or wss://). Used when you share through a relay.",
    { type: "string", default: "" },
  ),
  "share.defaultPermissions": setting(
    "share.defaultPermissions",
    "Default guest permissions",
    "What a guest may do when you start sharing. You can change it per guest.",
    {
      type: "json-map",
      default: {
        edit: true,
        propose: true,
        terminal: false,
        git: false,
        meteredDirect: false,
      },
    },
  ),
  "share.hiddenFromGuests": setting(
    "share.hiddenFromGuests",
    "Hidden from guests",
    "Glob patterns of files guests cannot see, list, search, or open. A pattern without / matches a name at any depth. .git is always hidden.",
    { type: "string[]", default: DEFAULT_HIDDEN_FROM_GUESTS },
  ),
  "index.enabled": setting(
    "index.enabled",
    "Project index",
    "Build a local index of workspace files, symbols and imports.",
    { type: "boolean", default: true },
  ),
  "index.exclude": setting(
    "index.exclude",
    "Index exclusions",
    "Glob patterns to exclude from project indexing.",
    {
      type: "string[]",
      default: ["**/node_modules/**", "**/target/**", "**/dist/**"] as string[],
    },
  ),
  "agents.includeProjectMemory": {
    ...setting(
      "agents.includeProjectMemory",
      "Include project memory",
      "Offer a removable attachment for enabled memory items.",
      { type: "boolean", default: false },
    ),
    hidden: true,
  },
  "workflows.items": {
    ...setting(
      "workflows.items",
      "Saved workflows",
      "Reusable mission presets.",
      { type: "json-array", default: [] },
    ),
    hidden: true,
  },
  "environments.profiles": {
    ...setting(
      "environments.profiles",
      "Environment profiles",
      "Saved working directories, shells, variables, and tasks.",
      { type: "json-array", default: [] },
    ),
    hidden: true,
  },
  "environments.active": {
    ...setting(
      "environments.active",
      "Active environment",
      "Profile applied to new terminals and tasks.",
      { type: "string", default: "" },
    ),
    hidden: true,
  },
  "health.runAfterAgentTurn": setting(
    "health.runAfterAgentTurn",
    "Test after agent turns",
    "Run the active environment’s test tasks after an agent changes files.",
    { type: "boolean", default: false },
  ),

  "lsp.enabled": setting(
    "lsp.enabled",
    "Language servers",
    "Start installed language servers when opening a supported file.",
    { type: "boolean", default: true },
  ),
  "lsp.servers": {
    ...setting(
      "lsp.servers",
      "Language server overrides",
      "Configure executable and arguments by language.",
      { type: "json-map", default: {} },
    ),
    hidden: true,
  },

  "layout.mode": setting(
    "layout.mode",
    "Layout",
    "Choose the chat-first layout or the IDE layout.",
    { type: "enum", default: "chat", enumValues: ["chat", "ide"] as const },
  ),
  "layout.workbenchWidth": {
    ...setting(
      "layout.workbenchWidth",
      "Workbench width",
      "Width as a percentage of the window.",
      { type: "number", default: 52, min: 20, max: 75 },
    ),
    hidden: true,
  },
  "layout.chatSidebarWidth": {
    ...setting(
      "layout.chatSidebarWidth",
      "Chat sidebar width",
      "Width of the chat navigation.",
      { type: "number", default: 272, min: 220, max: 420 },
    ),
    hidden: true,
  },
  "layout.workbenchMaximized": {
    ...setting(
      "layout.workbenchMaximized",
      "Workbench maximized",
      "Expand the workbench over the conversation.",
      { type: "boolean", default: false },
    ),
    hidden: true,
  },
  "checkpoints.auto": setting(
    "checkpoints.auto",
    "Automatic checkpoints",
    "Snapshot before editing agent turns.",
    { type: "boolean", default: true },
  ),
  "checkpoints.exclude": setting(
    "checkpoints.exclude",
    "Checkpoint exclusions",
    "Additional Git ignore patterns.",
    { type: "string[]", default: [] },
  ),
  "checkpoints.maxFiles": setting(
    "checkpoints.maxFiles",
    "Maximum snapshot files",
    "Maximum file count per checkpoint.",
    { type: "number", default: 50000, min: 1, max: 1000000, integer: true },
  ),
  "checkpoints.maxBytes": setting(
    "checkpoints.maxBytes",
    "Maximum snapshot bytes",
    "Maximum total file bytes per checkpoint.",
    {
      type: "number",
      default: 1073741824,
      min: 1,
      max: 1073741824,
      integer: true,
    },
  ),
  "checkpoints.keepAutomatic": setting(
    "checkpoints.keepAutomatic",
    "Automatic checkpoints to keep",
    "Maximum recent unnamed automatic checkpoints.",
    { type: "number", default: 50, min: 0, max: 10000, integer: true },
  ),
  "checkpoints.maxAgeDays": setting(
    "checkpoints.maxAgeDays",
    "Maximum automatic checkpoint age",
    "Age in days for unnamed automatic checkpoints.",
    { type: "number", default: 30, min: 0, max: 3650, integer: true },
  ),
  "notifications.enabled": setting(
    "notifications.enabled",
    "Notifications",
    "Show desktop notifications when the app is out of focus.",
    { type: "boolean", default: false },
  ),
  "notifications.onTurnFinished": setting(
    "notifications.onTurnFinished",
    "Agent turn finished",
    "Notify when an agent turn finishes or fails.",
    { type: "boolean", default: true },
  ),
  "notifications.onNeedsAttention": setting(
    "notifications.onNeedsAttention",
    "Needs attention",
    "Notify when permissions or mission approvals are requested.",
    { type: "boolean", default: true },
  ),
  "notifications.sound": setting(
    "notifications.sound",
    "Notification sound",
    "Play a short chime with desktop notifications.",
    { type: "boolean", default: false },
  ),
  "appearance.customVoices": setting(
    "appearance.customVoices",
    "Custom Voices",
    "User voice profiles",
    { type: "json-array", default: [] as JsonValue[] },
  ),
  "themeStudio.draft": setting(
    "themeStudio.draft",
    "Theme Studio Draft",
    "Last Theme Studio draft",
    { type: "json-array", default: [] as JsonValue[] },
  ),

  "audit.retentionDays": setting(
    "audit.retentionDays",
    "Audit log retention days",
    "Older audit entries are removed in the background. Never less than 30 days.",
    { type: "number", default: 365, min: 30, max: 3650 },
  ),
  "audit.maxRows": setting(
    "audit.maxRows",
    "Audit log entries kept",
    "Only the newest entries are kept. Never fewer than 10,000.",
    { type: "number", default: 100000, min: 10000, max: 1000000 },
  ),
  "agents.eventRetentionDays": setting(
    "agents.eventRetentionDays",
    "Agent event retention days",
    "Older agent events move to a compressed archive per session; 0 keeps everything. Messages, tool results, permission decisions and the latest turn are never moved, nor anything of a running, interrupted or resumable session.",
    { type: "number", default: 0, min: 0, max: 3650 },
  ),
  "agents.eventsPerSession": setting(
    "agents.eventsPerSession",
    "Agent events kept per session",
    "Beyond this many stored events, the oldest move to the session's archive; 0 keeps everything, otherwise at least 1,000. The same events are never moved as for the age limit.",
    { type: "number", default: 0, min: 0, max: 10000000 },
  ),
  "privacy.usageRetentionDays": setting(
    "privacy.usageRetentionDays",
    "Usage retention days",
    "Older usage records are removed when the host starts.",
    { type: "number", default: 365, min: 1, max: 3650 },
  ),

  "background.animation": setting(
    "background.animation",
    "Animation",
    "Animate the workspace background",
    {
      type: "enum",
      default: "none",
      enumValues: ["none", "petals", "stars"] as const,
    },
  ),
  "background.animationDensity": setting(
    "background.animationDensity",
    "Animation Density",
    "Number of particles",
    {
      type: "enum",
      default: "medium",
      enumValues: ["low", "medium", "high"] as const,
    },
  ),
  "background.animationSpeed": setting(
    "background.animationSpeed",
    "Animation Speed",
    "Particle speed multiplier",
    { type: "number", default: 1, min: 0.25, max: 3, integer: false },
  ),
  "background.animationColor": setting(
    "background.animationColor",
    "Animation Color",
    "Hex petal color. Empty uses the theme accent",
    { type: "string", default: "" },
  ),
  "background.wallpaper": setting(
    "background.wallpaper",
    "Wallpaper",
    "Active wallpaper reference",
    { type: "string", default: "" },
  ),
  "background.slideshow": setting(
    "background.slideshow",
    "Slideshow Images",
    "Wallpaper references used in the slideshow",
    { type: "string[]", default: [] as string[] },
  ),
  "background.slideshowMinutes": setting(
    "background.slideshowMinutes",
    "Slideshow Minutes",
    "Minutes between wallpapers",
    { type: "number", default: 5, min: 1, max: 240 },
  ),
  "background.wallpaperOpacity": setting(
    "background.wallpaperOpacity",
    "Wallpaper Opacity",
    "Image opacity as a percentage",
    { type: "number", default: 100, min: 10, max: 100 },
  ),
  "background.wallpaperFit": setting(
    "background.wallpaperFit",
    "Wallpaper Fit",
    "How the image fills the viewport",
    {
      type: "enum",
      default: "cover",
      enumValues: ["cover", "contain"] as const,
    },
  ),
  "background.wallpaperPosition": setting(
    "background.wallpaperPosition",
    "Wallpaper Position",
    "Align the image horizontally",
    {
      type: "enum",
      default: "right",
      enumValues: ["left", "center", "right"] as const,
    },
  ),
  "background.wallpaperBlur": setting(
    "background.wallpaperBlur",
    "Wallpaper Blur",
    "Image blur in pixels",
    { type: "number", default: 0, min: 0, max: 24 },
  ),
  "background.wallpaperOffsetX": setting(
    "background.wallpaperOffsetX",
    "Wallpaper Horizontal Offset",
    "Shift the image by a percentage of the viewport width",
    { type: "number", default: 0, min: -50, max: 50 },
  ),
  "background.surfaceOpacity": setting(
    "background.surfaceOpacity",
    "Surface Opacity",
    "Editor and shell surface opacity with a background",
    { type: "number", default: 85, min: 40, max: 100 },
  ),
  "appearance.femboyMode": setting(
    "appearance.femboyMode",
    "Femboy Mode ♡",
    "Pink theme, falling petals, your wallpapers, cute wording, and the femboy chat persona.",
    { type: "boolean", default: false },
  ),
  "appearance.femboyVariant": setting(
    "appearance.femboyVariant",
    "Femboy Variant",
    "Choose the light or night palette for Femboy Mode",
    { type: "enum", default: "light", enumValues: ["light", "night"] as const },
  ),
  "appearance.femboyMode.previous": setting(
    "appearance.femboyMode.previous",
    "Previous Preset Settings",
    "Stored values to restore after Femboy Mode",
    { type: "json-array", default: [] as JsonValue[], hidden: true },
  ),
  "agents.claude.executable": setting(
    "agents.claude.executable",
    "Claude Code Executable",
    "Path to the installed Claude Code CLI. Empty searches PATH.",
    { type: "string", default: "" },
  ),
  "agents.codex.executable": setting(
    "agents.codex.executable",
    "Codex Executable",
    "Path to the installed Codex CLI. Empty searches PATH.",
    { type: "string", default: "" },
  ),
  "github.executable": setting(
    "github.executable",
    "GitHub CLI Executable",
    "Path to the installed GitHub CLI (gh) used for pull requests. Empty searches PATH.",
    { type: "string", default: "" },
  ),
  "agents.showCliIntegrations": setting(
    "agents.showCliIntegrations",
    "Show CLI integrations",
    "Also list the direct CLI integrations for Claude Code and Codex (these report token usage, and Claude Code its rate limits)",
    { type: "boolean", default: false },
  ),
  "agents.acp.custom": setting(
    "agents.acp.custom",
    "Custom ACP Agents",
    "For ACP-compatible agents that are not built in, such as Gemini CLI. The command is run as-is on your machine.",
    { type: "json-array", default: [] as JsonValue[] },
  ),
  "agents.defaultAdapter": setting(
    "agents.defaultAdapter",
    "Default Adapter",
    "Preferred installed agent for a new chat",
    { type: "string", default: "claude-acp" },
  ),
  "agents.defaultModel": setting(
    "agents.defaultModel",
    "Default Model",
    "Optional model name for new chats",
    { type: "string", default: "" },
  ),
  "layout.agentPanelWidth": setting(
    "layout.agentPanelWidth",
    "Agent Panel Width",
    "Width of the right agent panel",
    { hidden: true, type: "number", default: 420, min: 320, max: 760 },
  ),
  "layout.agentPanelVisible": setting(
    "layout.agentPanelVisible",
    "Agent Panel Visible",
    "Show the agent conversation panel",
    { hidden: true, type: "boolean", default: false },
  ),
  "orchestrator.maxConcurrentProcesses": setting(
    "orchestrator.maxConcurrentProcesses",
    "Concurrent Agent Processes",
    "Agent processes this host runs at once: turns you start, and the agent turns and validation commands of missions and arenas. A turn you start beyond it is refused.",
    { type: "number", default: 4, min: 1, max: 64 },
  ),
  "agents.memoryLimitMiB": setting(
    "agents.memoryLimitMiB",
    "Agent Memory Ceiling (MiB)",
    "Linux only: each agent process may reserve at most this much address space (setrlimit RLIMIT_AS before it starts; inherited by its children, each counted on its own). 0 sets no ceiling. Not enforced on macOS or Windows. Node-based agent CLIs need several GiB of address space to start.",
    { type: "number", default: 0, min: 0, max: 1048576 },
  ),
  "agents.defaultPersona": setting(
    "agents.defaultPersona",
    "Default Persona",
    "Default persona for new chats",
    { type: "string", default: "" },
  ),
  "appearance.voice": setting(
    "appearance.voice",
    "Voice",
    "Wording used in the interface",
    { type: "string", default: "default" },
  ),
  "appearance.theme": setting(
    "appearance.theme",
    "Theme",
    "Active color theme",
    { type: "string", default: "mono-dark" },
  ),
  "appearance.accent": setting(
    "appearance.accent",
    "Accent Color",
    "Hex color. Empty uses the theme accent",
    { type: "string", default: "" },
  ),
  "appearance.uiFontFamily": setting(
    "appearance.uiFontFamily",
    "UI Font Family",
    "Empty uses the default interface font",
    { type: "string", default: "" },
  ),
  "appearance.uiFontSize": setting(
    "appearance.uiFontSize",
    "UI Font Size",
    "Base interface text size in pixels",
    { type: "number", default: 14, min: 11, max: 16 },
  ),
  "appearance.density": setting(
    "appearance.density",
    "Density",
    "Spacing of rows and controls",
    {
      type: "enum",
      default: "comfortable",
      enumValues: ["compact", "comfortable", "spacious"] as const,
    },
  ),
  "appearance.motion": setting(
    "appearance.motion",
    "Motion",
    "Control interface animations",
    {
      type: "enum",
      default: "system",
      enumValues: ["system", "on", "off"] as const,
    },
  ),
  "appearance.customThemes": setting(
    "appearance.customThemes",
    "Custom Themes",
    "Imported theme definitions",
    { type: "json-array", default: [] as JsonValue[] },
  ),
  "keybindings.overrides": setting(
    "keybindings.overrides",
    "Keybinding Overrides",
    "User shortcuts and explicitly unbound commands",
    { type: "json-object", default: {} as Record<string, string | null> },
  ),
  "search.exclude": setting(
    "search.exclude",
    "Files to Exclude",
    "Glob patterns ignored by search and quick open",
    { type: "string[]", default: ["**/node_modules/**"] },
  ),
  "search.useIgnoreFiles": setting(
    "search.useIgnoreFiles",
    "Use Ignore Files",
    "Respect .gitignore and other ignore files",
    { type: "boolean", default: true },
  ),
  "search.maxResults": setting(
    "search.maxResults",
    "Maximum Results",
    "The maximum matches in one search",
    { type: "number", default: 10000, min: 100, max: 100000 },
  ),
  "editor.breadcrumbs": setting(
    "editor.breadcrumbs",
    "Breadcrumbs",
    "Show the workspace path under editor tabs",
    { type: "boolean", default: true },
  ),
  "editor.fontSize": setting(
    "editor.fontSize",
    "Font Size",
    "Text size in pixels",
    { type: "number", default: 13, min: 8, max: 32 },
  ),
  "editor.fontFamily": setting(
    "editor.fontFamily",
    "Font Family",
    "Empty uses the theme's monospace font",
    { type: "string", default: "" },
  ),
  "editor.lineHeight": setting(
    "editor.lineHeight",
    "Line Height",
    "Line height in pixels",
    { type: "number", default: 20, min: 12, max: 40 },
  ),
  "editor.tabSize": setting(
    "editor.tabSize",
    "Tab Size",
    "Columns per tab stop",
    { type: "number", default: 2, min: 1, max: 8 },
  ),
  "editor.insertSpaces": setting(
    "editor.insertSpaces",
    "Insert Spaces",
    "Indent with spaces",
    { type: "boolean", default: true },
  ),
  "editor.detectIndentation": setting(
    "editor.detectIndentation",
    "Detect Indentation",
    "Use indentation detected in the file",
    { type: "boolean", default: true },
  ),
  "editor.wordWrap": setting(
    "editor.wordWrap",
    "Word Wrap",
    "Wrap long lines",
    { type: "enum", default: "off", enumValues: ["off", "on"] as const },
  ),
  "editor.minimap": setting(
    "editor.minimap",
    "Minimap",
    "Show a condensed view of the document",
    { type: "boolean", default: false },
  ),
  "editor.renderWhitespace": setting(
    "editor.renderWhitespace",
    "Render Whitespace",
    "Choose which spaces and tabs are visible",
    {
      type: "enum",
      default: "none",
      enumValues: ["none", "boundary", "all"] as const,
    },
  ),
  "editor.formatOnSave": setting(
    "editor.formatOnSave",
    "Format on Save",
    "Format the document before saving",
    { type: "boolean", default: false },
  ),
  "files.autoSave": setting(
    "files.autoSave",
    "Auto Save",
    "Choose when the editor saves changes automatically",
    {
      type: "enum",
      default: "off",
      enumValues: ["off", "afterDelay", "onFocusChange"] as const,
    },
  ),
  "files.autoSaveDelay": setting(
    "files.autoSaveDelay",
    "Auto Save Delay",
    "Milliseconds from the last edit to auto save",
    { type: "number", default: 1000, min: 200, max: 60000 },
  ),
  "terminal.fontFamily": setting(
    "terminal.fontFamily",
    "Font Family",
    "Empty uses the theme’s monospace font",
    { type: "string", default: "" },
  ),
  "terminal.fontSize": setting(
    "terminal.fontSize",
    "Font Size",
    "Terminal text size in pixels",
    { type: "number", default: 13, min: 8, max: 32 },
  ),
  "terminal.lineHeight": setting(
    "terminal.lineHeight",
    "Line Height",
    "Terminal line height multiplier",
    { type: "number", default: 1.2, min: 1, max: 2, integer: false },
  ),
  "terminal.cursorBlink": setting(
    "terminal.cursorBlink",
    "Blink Cursor",
    "Blink the terminal cursor",
    { type: "boolean", default: false },
  ),
  "terminal.cursorStyle": setting(
    "terminal.cursorStyle",
    "Cursor Style",
    "Shape of the terminal cursor",
    {
      type: "enum",
      default: "block",
      enumValues: ["block", "bar", "underline"] as const,
    },
  ),
  "terminal.scrollback": setting(
    "terminal.scrollback",
    "Scrollback",
    "Lines kept in the terminal viewport history",
    { type: "number", default: 5000, min: 100, max: 100000 },
  ),
  "terminal.defaultShell": setting(
    "terminal.defaultShell",
    "Default Shell",
    "Empty uses the host default shell",
    { type: "string", default: "" },
  ),
  "terminal.copyOnSelect": setting(
    "terminal.copyOnSelect",
    "Copy on Select",
    "Copy terminal selections to the clipboard",
    { type: "boolean", default: false },
  ),
  "layout.panelHeight": setting(
    "layout.panelHeight",
    "Panel Height",
    "Height of the terminal panel in pixels",
    {
      hidden: true,
      type: "number",
      default: 280,
      min: 120,
      max: Number.MAX_SAFE_INTEGER,
    },
  ),
  "layout.panelVisible": setting(
    "layout.panelVisible",
    "Panel Visible",
    "Show the terminal panel",
    { hidden: true, type: "boolean", default: false },
  ),
  "layout.sidebarWidth": setting(
    "layout.sidebarWidth",
    "Sidebar Width",
    "Width of the Explorer sidebar in pixels",
    { hidden: true, type: "number", default: 260, min: 180, max: 520 },
  ),
  "layout.sidebarCollapsed": setting(
    "layout.sidebarCollapsed",
    "Sidebar Collapsed",
    "Hide the Explorer sidebar",
    { hidden: true, type: "boolean", default: false },
  ),
} as const;

export type SettingKey = keyof typeof registry;
type ValueOf<E> = E extends { enumValues: readonly (infer V extends string)[] }
  ? V
  : E extends { type: "number" }
    ? number
    : E extends { type: "json-array" }
      ? JsonValue[]
      : E extends { type: "json-map" }
        ? Record<string, JsonValue>
        : E extends { type: "json-object" }
          ? Record<string, string | null>
          : E extends { type: "string[]" }
            ? string[]
            : E extends { type: "string" }
              ? string
              : boolean;

export type SettingValue<K extends SettingKey> = ValueOf<(typeof registry)[K]>;
export function isSettingKey(key: string): key is SettingKey {
  return Object.hasOwn(registry, key);
}

export function validSetting<K extends SettingKey>(
  key: K,
  value: unknown,
): value is SettingValue<K> {
  if (key === "workflows.items") return validWorkflows(value);
  if (key === "environments.profiles") return validProfiles(value);
  if (key === "agents.acp.custom") return validCustomAgents(value, true);
  if (key === "appearance.accent" || key === "background.animationColor")
    return (
      typeof value === "string" &&
      (value === "" || /^#(?:[a-f\d]{3}|[a-f\d]{6})$/i.test(value))
    );
  const entry: Entry = registry[key];
  switch (entry.type) {
    case "number":
      return (
        typeof value === "number" &&
        Number.isFinite(value) &&
        (entry.integer === false || Number.isInteger(value)) &&
        value >= entry.min &&
        value <= entry.max
      );
    case "json-array":
      return Array.isArray(value);
    case "json-map":
      return (
        value !== null && typeof value === "object" && !Array.isArray(value)
      );
    case "json-object":
      return (
        !!value &&
        typeof value === "object" &&
        !Array.isArray(value) &&
        Object.values(value).every(
          (item: unknown) =>
            item === null || (typeof item === "string" && item.trim() !== ""),
        )
      );
    case "string[]":
      return (
        Array.isArray(value) && value.every((item) => typeof item === "string")
      );
    case "enum":
      return typeof value === "string" && entry.enumValues.includes(value);
    default:
      return typeof value === entry.type;
  }
}
