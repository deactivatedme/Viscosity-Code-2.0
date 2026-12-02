export type TabKind =
  | "text"
  | "diff"
  | "git-diff"
  | "markdown-preview"
  | "image"
  | "architecture-map"
  | "project-memory"
  | "health"
  | "workflows"
  | "devin"
  | "external-file"
  | "settings"
  | "server"
  | "stack"
  | "timeline"
  | "dashboard"
  | "audit"
  | "git-history"
  | "arena"
  | "arena-new"
  | "arena-scoreboard"
  | "checkpoint-diff"
  | "theme-studio"
  | "stats-card"
  | "mission"
  | "mission-new"
  | "ref-diff";
export type TabDescriptor = {
  kind: TabKind;
  path: string;
  staged?: boolean;
};

const prefixes = [
  "diff",
  "markdown-preview",
  "image",
  "architecture-map",
  "project-memory",
  "health",
  "workflows",
  "devin",
  "external-file",
  "settings",
  "stack",
  "server",
  "timeline",
  "dashboard",
  "audit",
  "git-history",
  "arena",
  "arena-new",
  "arena-scoreboard",
  "checkpoint-diff",
  "theme-studio",
  "stats-card",
  "mission",
  "mission-new",
] as const;
export function tabKey(kind: TabKind, path: string, staged = false) {
  if (kind === "git-diff")
    return `git-diff:${staged ? "index" : "worktree"}:${path}`;
  return kind === "text" ? path : `${kind}:${path}`;
}

export type RefDiff = {
  root: string;
  path: string;
  original: string;
  base: string;
  head: string;
  line?: number;
};

export function refDiffKey(ref: RefDiff) {
  return "ref-diff:" + JSON.stringify(ref);
}

export function readRefDiff(key: string): RefDiff | undefined {
  if (!key.startsWith("ref-diff:")) return;
  try {
    const value = JSON.parse(key.slice(9)) as Partial<RefDiff>;
    if (
      value &&
      typeof value.root === "string" &&
      typeof value.path === "string" &&
      typeof value.original === "string" &&
      typeof value.base === "string" &&
      typeof value.head === "string"
    )
      return value as RefDiff;
  } catch {
    return undefined;
  }
}

export function workspaceFile(tab: TabDescriptor) {
  return ![
    "architecture-map",
    "project-memory",
    "health",
    "workflows",
    "devin",
    "external-file",
    "settings",
    "stack",
    "server",
    "timeline",
    "dashboard",
    "audit",
    "git-history",
    "arena",
    "arena-new",
    "arena-scoreboard",
    "checkpoint-diff",
    "theme-studio",
    "stats-card",
    "mission",
    "mission-new",
    "ref-diff",
  ].includes(tab.kind);
}

export function describeTab(key: string): TabDescriptor {
  if (key.startsWith("ref-diff:"))
    return { kind: "ref-diff", path: readRefDiff(key)?.path ?? "" };
  for (const stage of ["index", "worktree"]) {
    const prefix = `git-diff:${stage}:`;
    if (key.startsWith(prefix))
      return {
        kind: "git-diff",
        path: key.slice(prefix.length),
        staged: stage === "index",
      };
  }
  for (const kind of prefixes) {
    const prefix = kind + ":";
    if (key.startsWith(prefix)) return { kind, path: key.slice(prefix.length) };
  }
  return { kind: "text", path: key };
}

const mime: Record<string, string> = {
  png: "image/png",
  jpg: "image/jpeg",
  jpeg: "image/jpeg",
  gif: "image/gif",
  webp: "image/webp",
  bmp: "image/bmp",
  ico: "image/x-icon",
  svg: "image/svg+xml",
};
export function imageMime(path: string) {
  return mime[path.split(".").at(-1)?.toLowerCase() ?? ""];
}

export const SETTINGS_TAB = tabKey("settings", "");

export function editableTab(tab: TabDescriptor) {
  return tab.kind === "text" || (tab.kind === "git-diff" && !tab.staged);
}
