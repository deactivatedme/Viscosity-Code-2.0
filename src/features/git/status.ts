import type { GitInfo } from "../../protocol/generated/GitInfo";
import type { GitStatusFile } from "../../protocol/generated/GitStatusFile";

export type GitSection = "conflicts" | "staged" | "changes" | "untracked";
export type ChangeRow = {
  file: GitStatusFile;
  section: GitSection;
  letter: string;
};
export type GitDecoration = { letter: string; folder?: boolean };

export function changedFileCount(files: readonly GitStatusFile[]) {
  return new Set(files.map(({ path }) => path)).size;
}

export function groupChanges(files: readonly GitStatusFile[]) {
  const groups: Record<GitSection, ChangeRow[]> = {
    conflicts: [],
    staged: [],
    changes: [],
    untracked: [],
  };
  for (const file of files) {
    const add = (section: GitSection, letter: string) =>
      groups[section].push({ file, section, letter });
    if (file.conflicted) add("conflicts", "U");
    else if (file.untracked) add("untracked", "?");
    else {
      if (file.index !== ".") add("staged", file.index);
      if (file.worktree !== ".") add("changes", file.worktree);
    }
  }
  return groups;
}

export function gitPath(root: string, relative: string) {
  const separator = root.includes("\\") && !root.startsWith("/") ? "\\" : "/";
  return (
    root.replace(/[\\/]$/, "") + separator + relative.split("/").join(separator)
  );
}

export function relativeGitPath(root: string, path: string) {
  const prefix = gitPath(root, "");
  const windows = prefix.endsWith("\\");
  if (
    !(windows
      ? path.toLowerCase().startsWith(prefix.toLowerCase())
      : path.startsWith(prefix))
  )
    return;
  const relative = path.slice(prefix.length);
  return windows ? relative.replaceAll("\\", "/") : relative;
}

export function decorations(root: string, files: readonly GitStatusFile[]) {
  const result = new Map<string, GitDecoration>();
  for (const file of files) {
    const letter = file.conflicted
      ? "U"
      : file.untracked
        ? "?"
        : file.worktree !== "."
          ? file.worktree
          : file.index;
    if (letter !== "D") result.set(gitPath(root, file.path), { letter });
    const parts = file.path.split("/");
    for (let depth = 1; depth < parts.length; depth++) {
      const parent = gitPath(root, parts.slice(0, depth).join("/"));
      if (!result.has(parent)) result.set(parent, { letter, folder: true });
    }
  }
  return result;
}

export function branchText(info: GitInfo, count: number) {
  const position =
    info.branch ??
    (info.detachedHead ? `${info.detachedHead} (detached)` : "HEAD");
  const tracking =
    info.upstream && (info.ahead || info.behind)
      ? ` ↑${info.ahead ?? 0} ↓${info.behind ?? 0}`
      : "";
  return `⎇ ${position}${tracking}${count ? " *" : ""}`;
}
