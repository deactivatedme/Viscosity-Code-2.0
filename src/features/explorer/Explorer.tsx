import { gitStore } from "../git/GitSession";
import {
  ChevronDown,
  ChevronRight,
  File,
  FilePlus,
  FolderPlus,
  Folder,
  FolderOpen,
  RefreshCw,
  ChevronsDownUp,
} from "lucide-react";
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import type { CSSProperties, KeyboardEvent, DragEvent } from "react";
import { IconButton } from "../../design/primitives/controls";
import type { HostConnection } from "../../host/connection";
import type { FsChange } from "../../protocol/generated/FsChange";
import type { Workspace } from "../../protocol/generated/Workspace";
import { registerCommand, runCommand } from "../../shell/commands";
import { setContext } from "../../shell/contexts";
import { showError } from "../../shell/toasts";
import { workspaceStore } from "../workspace/workspaceStore";
import {
  flushWorkspaceState,
  objectState,
  updateWorkspaceState,
} from "../workspace/workspaceState";
import {
  affectedParents,
  applyRead,
  collapseAll,
  newTree,
  toggleDirectory,
  visibleRows,
} from "./treeModel";
import type { TreeModel, TreeRow } from "./treeModel";
import { useFileOperations } from "./useFileOperations";
import { InlineName } from "./InlineName";
import { joinPath } from "./paths";
import styles from "./explorer.module.css";
import { OpenByOthers, useOpenByOthers } from "../codeshare/ExplorerPresence";
import { missingPermission, useAllowed } from "../codeshare/store";

function initialState(workspace: Workspace) {
  const state = objectState(workspace.state);
  const explorer = objectState(state.explorer ?? null);
  const expanded = Array.isArray(explorer.expanded)
    ? explorer.expanded.filter(
        (path): path is string => typeof path === "string",
      )
    : [];
  return { explorer, expanded };
}

export function Explorer({
  host,
  workspace,
  os,
  openFile,
  diskChange,
  movePath,
  deletedPath,
}: {
  host: HostConnection;
  workspace: Workspace;
  os: string;
  openFile(path: string): void;
  diskChange(changes: FsChange[]): Promise<void> | undefined;
  movePath(from: string, to: string): Promise<void>;
  deletedPath(path: string): void;
}) {
  const root = workspace.rootPath;
  const git = gitStore((state) => state.decorations);
  const presence = useOpenByOthers();
  const canEdit = useAllowed("edit");
  const [initial] = useState(() => initialState(workspace));
  const [tree, setTree] = useState(() =>
    newTree(root, initial.expanded, os === "windows" ? "\\" : "/"),
  );
  const treeNode = useRef<HTMLDivElement>(null);
  const selection = useRef<string | undefined>(undefined);
  const model = useRef(tree);
  const mounted = useRef(false);
  const reading = useRef(new Map<string, symbol>());
  const failed = useRef(new Set<string>());
  const [focused, setFocused] = useState<string>();
  const nodes = useRef(new Map<string, HTMLElement>());
  const lastSaved = useRef(initial.expanded.join("\0"));
  const requestedPath = useRef<string | null>(null);
  const selectedPath = workspaceStore((state) => state.selectedPath);
  const rows = useMemo(() => visibleRows(tree), [tree]);
  const active = rows.some(({ entry }) => entry.path === focused)
    ? focused
    : rows[0]?.entry.path;

  const update = useCallback((change: (previous: TreeModel) => TreeModel) => {
    const next = change(model.current);
    if (next === model.current) return;
    model.current = next;
    setTree(next);
  }, []);

  const read = useCallback(
    async (path: string, refresh = false) => {
      if (!refresh && (reading.current.has(path) || failed.current.has(path)))
        return;
      const request = Symbol(path);
      reading.current.set(path, request);
      try {
        const { entries } = await host.call("fs.readDir", { path });
        if (!mounted.current || reading.current.get(path) !== request) return;
        const current = model.current;
        if (
          path === root ||
          [...current.children.values()].some((children) =>
            children.some(
              (entry) => entry.path === path && entry.kind === "dir",
            ),
          )
        ) {
          failed.current.delete(path);
          update((previous) => applyRead(previous, path, entries));
        }
      } catch (error) {
        if (mounted.current && reading.current.get(path) === request) {
          failed.current.add(path);
          showError(error);
        }
      } finally {
        if (reading.current.get(path) === request) reading.current.delete(path);
      }
    },
    [host, root, update],
  );

  useEffect(() => {
    mounted.current = true;
    let live = true;
    let watchId: number | undefined;
    const unwatch = (id: number) =>
      host.call("fs.unwatch", { watchId: id }).catch(showError);
    const stopEvents = host.on("fs.changed", (event) => {
      if (!live || event.watchId !== watchId) return;
      void diskChange(event.changes)?.catch(showError);
      for (const parent of affectedParents(model.current, event.changes))
        void read(parent, true);
    });
    // Change events were dropped: read every directory that is loaded again.
    const stopLost = host.on("host.eventsLost", () => {
      for (const path of model.current.children.keys()) void read(path, true);
    });
    void host
      .call("fs.watch", { path: root })
      .then((result) => {
        if (live) watchId = result.watchId;
        else void unwatch(result.watchId);
      })
      .catch(showError)
      .finally(() => {
        if (live) void read(root, true);
      });
    return () => {
      live = false;
      mounted.current = false;
      stopEvents();
      stopLost();
      if (watchId !== undefined) void unwatch(watchId);
      setContext("explorerFocus", false);
    };
  }, [host, root, read, diskChange]);

  useEffect(() => {
    for (const { entry } of rows) {
      if (
        entry.kind === "dir" &&
        tree.expanded.has(entry.path) &&
        !tree.children.has(entry.path)
      )
        void read(entry.path);
    }
  }, [rows, tree, read]);

  useEffect(() => {
    const expanded = [...tree.expanded];
    const serialized = expanded.join("\0");
    if (lastSaved.current === serialized) return;
    lastSaved.current = serialized;
    updateWorkspaceState(host, workspace, "explorer", {
      ...initial.explorer,
      expanded,
    });
  }, [tree.expanded, host, workspace, initial]);

  useEffect(
    () => () => {
      void flushWorkspaceState(host, workspace.id);
    },
    [host, workspace.id],
  );

  useEffect(() => {
    if (!selectedPath) return;
    const separator = os === "windows" ? "\\" : "/";
    const prefix = root.endsWith(separator) ? root : root + separator;
    if (!selectedPath.startsWith(prefix)) return;
    const parents = selectedPath
      .slice(prefix.length)
      .split(separator)
      .slice(0, -1);
    let directory = root.endsWith(separator) ? root.slice(0, -1) : root;
    update((previous) => {
      const expanded = new Set(previous.expanded);
      for (const part of parents) {
        directory += separator + part;
        expanded.add(directory);
      }
      return expanded.size === previous.expanded.size
        ? previous
        : { ...previous, expanded };
    });
  }, [selectedPath, root, os, update]);

  useEffect(() => {
    if (selectedPath)
      nodes.current.get(selectedPath)?.scrollIntoView({ block: "nearest" });
  }, [selectedPath, rows]);

  useEffect(
    () =>
      registerCommand({
        category: "Explorer",
        id: "explorer.openFile",
        title: "Open File",
        hidden: true,
        run() {
          if (requestedPath.current) openFile(requestedPath.current);
        },
      }),
    [openFile],
  );

  useEffect(() => {
    const stopRefresh = registerCommand({
      category: "Explorer",
      id: "explorer.refresh",
      title: "Refresh",
      async run() {
        failed.current.clear();
        const loaded = [
          root,
          ...Array.from(model.current.children.keys()).filter(
            (path) => path !== root,
          ),
        ];
        const pending = visibleRows(model.current)
          .filter(
            ({ entry }) =>
              entry.kind === "dir" &&
              model.current.expanded.has(entry.path) &&
              !model.current.children.has(entry.path),
          )
          .map(({ entry }) => entry.path);
        await Promise.all(
          [...loaded, ...pending].map((path) => read(path, true)),
        );
      },
    });
    const stopCollapse = registerCommand({
      category: "Explorer",
      id: "explorer.collapseAll",
      title: "Collapse All",
      run: () => update(collapseAll),
    });
    return () => {
      stopRefresh();
      stopCollapse();
    };
  }, [root, read, update]);

  function select(path?: string) {
    selection.current = path;
    setFocused(path);
  }

  function focus(path?: string) {
    select(path === root ? undefined : path);
    const element = path ? nodes.current.get(path) : undefined;
    (element ?? treeNode.current)?.focus();
  }

  function expand(path: string) {
    update((previous) =>
      path === root || previous.expanded.has(path)
        ? previous
        : toggleDirectory(previous, path),
    );
  }

  const ops = useFileOperations({
    host,
    root,
    separator: tree.separator,
    selected() {
      const path = selection.current;
      if (!path) return;
      for (const entries of model.current.children.values()) {
        const item = entries.find((entry) => entry.path === path);
        if (item) return item;
      }
    },
    reveal() {
      if (!selectedPath) return;
      const prefix = joinPath(root, "", tree.separator);
      if (!selectedPath.startsWith(prefix)) return;
      const parents = selectedPath
        .slice(prefix.length)
        .split(tree.separator)
        .slice(0, -1);
      let current = root;
      for (const part of parents) {
        current = joinPath(current, part, tree.separator);
        expand(current);
      }
      focus(selectedPath);
    },
    expand,
    read,
    openFile,
    movePath,
    deletedPath,
    focus,
  });

  function inline(depth: number) {
    const draft = ops.draft;
    if (!draft) return null;
    const label =
      draft.kind === "rename"
        ? draft.entry?.kind === "dir"
          ? "Rename folder"
          : "Rename file"
        : draft.kind === "dir"
          ? "New folder name"
          : "New file name";
    return (
      <InlineName
        label={label}
        value={draft.kind === "rename" ? draft.entry?.name : undefined}
        depth={depth}
        error={ops.error}
        commit={ops.commit}
        cancel={ops.cancel}
      />
    );
  }

  function dragOver(event: DragEvent, target: string) {
    if (!ops.hover(target)) return;
    event.preventDefault();
    event.dataTransfer.dropEffect = "move";
  }

  function drop(event: DragEvent, target: string) {
    event.preventDefault();
    void ops.drop(target);
  }

  function toggle(path: string) {
    failed.current.delete(path);
    update((previous) => toggleDirectory(previous, path));
  }

  function activate(row: TreeRow) {
    const { entry } = row;
    if (entry.kind === "dir") toggle(entry.path);
    else {
      requestedPath.current = entry.path;
      void runCommand("explorer.openFile");
    }
  }

  function arrow(
    event: KeyboardEvent<HTMLDivElement>,
    row: TreeRow,
    index: number,
  ) {
    const { entry, parent } = row;
    const directory = entry.kind === "dir";
    const expanded = tree.expanded.has(entry.path);
    switch (event.key) {
      case "ArrowDown":
        focus(rows[index + 1]?.entry.path);
        break;
      case "ArrowUp":
        focus(rows[index - 1]?.entry.path);
        break;
      case "Home":
        focus(rows[0]?.entry.path);
        break;
      case "End":
        focus(rows.at(-1)?.entry.path);
        break;
      case "ArrowRight":
        if (directory && !expanded) toggle(entry.path);
        else if (directory) focus(tree.children.get(entry.path)?.[0]?.path);
        break;
      case "ArrowLeft":
        if (directory && expanded) toggle(entry.path);
        else if (parent !== root) focus(parent);
        break;
      case "Enter":
        activate(row);
        break;
      default:
        return;
    }
    event.preventDefault();
  }

  return (
    <section
      className={styles.explorer}
      aria-labelledby="explorer-heading"
      onFocusCapture={() => setContext("explorerFocus", true)}
      onBlurCapture={(event) => {
        if (
          !(event.relatedTarget instanceof Node) ||
          !event.currentTarget.contains(event.relatedTarget)
        )
          setContext("explorerFocus", false);
      }}
    >
      <div className={styles.header}>
        <h2 id="explorer-heading" title={workspace.name}>
          {workspace.name}
        </h2>
        <div className={styles.actions}>
          <IconButton
            size="sm"
            label={
              canEdit ? "New File" : `New File. ${missingPermission("edit")}`
            }
            disabled={!canEdit}
            onClick={() => void runCommand("explorer.newFile")}
          >
            <FilePlus size={14} />
          </IconButton>
          <IconButton
            size="sm"
            label={
              canEdit
                ? "New Folder"
                : `New Folder. ${missingPermission("edit")}`
            }
            disabled={!canEdit}
            onClick={() => void runCommand("explorer.newFolder")}
          >
            <FolderPlus size={14} />
          </IconButton>
          <IconButton
            size="sm"
            label="Refresh"
            onClick={() => void runCommand("explorer.refresh")}
          >
            <RefreshCw size={14} />
          </IconButton>
          <IconButton
            size="sm"
            label="Collapse All"
            onClick={() => void runCommand("explorer.collapseAll")}
          >
            <ChevronsDownUp size={14} />
          </IconButton>
        </div>
      </div>
      <div
        role="tree"
        aria-labelledby="explorer-heading"
        className={styles.tree}
        ref={treeNode}
        tabIndex={rows.length ? -1 : 0}
        data-drop={ops.dropTarget === root}
        onClick={(event) => {
          if (event.target === event.currentTarget) focus();
        }}
        onContextMenu={(event) => {
          if (event.target !== event.currentTarget) return;
          event.preventDefault();
          focus();
          ops.menu({ x: event.clientX, y: event.clientY });
        }}
        onKeyDown={(event) => {
          if (event.key === "Escape") ops.cancelCut();
          if (
            event.key === "ContextMenu" ||
            (event.key === "F10" && event.shiftKey)
          ) {
            event.preventDefault();
            ops.menu({
              anchor:
                nodes.current.get(selection.current ?? "") ??
                event.currentTarget,
            });
          }
        }}
        onDragOver={(event) => {
          if (event.target === event.currentTarget) dragOver(event, root);
        }}
        onDragLeave={(event) => {
          if (
            !(event.relatedTarget instanceof Node) ||
            !event.currentTarget.contains(event.relatedTarget)
          )
            ops.leaveDrag();
        }}
        onDrop={(event) => {
          if (event.target === event.currentTarget) drop(event, root);
        }}
      >
        {ops.draft?.kind !== "rename" &&
          ops.draft?.parent === root &&
          inline(0)}
        {rows.map((row, index) => {
          const { entry, depth, position, siblings } = row;
          const directory = entry.kind === "dir";
          const expanded = directory && tree.expanded.has(entry.path);
          const icon = directory ? (
            expanded ? (
              <FolderOpen size={14} />
            ) : (
              <Folder size={14} />
            )
          ) : (
            <File size={14} />
          );
          if (
            ops.draft?.kind === "rename" &&
            ops.draft.entry?.path === entry.path
          ) {
            return <div key={entry.path}>{inline(depth)}</div>;
          }
          const insert =
            ops.draft?.kind !== "rename" && ops.draft?.parent === entry.path;
          return (
            <div key={entry.path} role="presentation">
              <div
                role="treeitem"
                ref={(node) => {
                  if (node) nodes.current.set(entry.path, node);
                  else nodes.current.delete(entry.path);
                }}
                aria-expanded={directory ? expanded : undefined}
                aria-selected={(focused ?? selectedPath) === entry.path}
                aria-level={depth + 1}
                aria-posinset={position}
                aria-setsize={siblings}
                tabIndex={entry.path === active ? 0 : -1}
                className={styles.row}
                style={{ "--depth": depth } as CSSProperties}
                data-cut={ops.cutPath === entry.path}
                data-drop={ops.dropTarget === entry.path}
                draggable
                onFocus={() => select(entry.path)}
                onContextMenu={(event) => {
                  event.preventDefault();
                  event.stopPropagation();
                  focus(entry.path);
                  ops.menu({ x: event.clientX, y: event.clientY });
                }}
                onDragStart={(event) => {
                  event.dataTransfer.setData("text/plain", entry.path);
                  event.dataTransfer.effectAllowed = "move";
                  ops.startDrag(entry);
                }}
                onDragEnd={ops.stopDrag}
                onDragOver={(event) => {
                  if (directory) {
                    event.stopPropagation();
                    dragOver(event, entry.path);
                  }
                }}
                onDragLeave={(event) => {
                  if (
                    directory &&
                    (!(event.relatedTarget instanceof Node) ||
                      !event.currentTarget.contains(event.relatedTarget))
                  )
                    ops.leaveDrag();
                }}
                onDrop={(event) => {
                  if (directory) {
                    event.stopPropagation();
                    drop(event, entry.path);
                  }
                }}
                onClick={() => {
                  focus(entry.path);
                  activate(row);
                }}
                onKeyDown={(event) => arrow(event, row, index)}
              >
                <span className={styles.chevron} aria-hidden="true">
                  {directory &&
                    (expanded ? (
                      <ChevronDown size={14} />
                    ) : (
                      <ChevronRight size={14} />
                    ))}
                </span>
                <span className={styles.icon} aria-hidden="true">
                  {icon}
                </span>
                <span
                  className={styles.name}
                  title={entry.name}
                  data-git-letter={
                    !directory ? git.get(entry.path)?.letter : undefined
                  }
                  data-git-decorated=""
                >
                  {entry.name}
                </span>
                {!directory && presence.has(entry.path) && (
                  <OpenByOthers participants={presence.get(entry.path) ?? []} />
                )}
                {git.has(entry.path) && (
                  <span
                    aria-hidden="true"
                    className={styles.gitDecoration}
                    data-git-letter={git.get(entry.path)?.letter}
                    data-git-decorated=""
                  >
                    {directory ? "•" : git.get(entry.path)?.letter}
                  </span>
                )}
              </div>
              {insert && inline(depth + 1)}
            </div>
          );
        })}
      </div>
    </section>
  );
}
