import { text } from "../voice/strings";
import { useEffect, useRef, useState } from "react";
import { confirm } from "../../design/primitives/Dialog";
import { showMenu } from "../../design/primitives/Menu";
import type { MenuItem } from "../../design/primitives/Menu";
import { HostError } from "../../host/connection";
import type { HostConnection } from "../../host/connection";
import type { DirEntry } from "../../protocol/generated/DirEntry";
import { registerCommand } from "../../shell/commands";
import type { Command } from "../../shell/commands";
import { showError } from "../../shell/toasts";
import { copyName, joinPath, parentPath, validateInlineName } from "./paths";
import { allowed } from "../codeshare/store";
import type { Separator } from "./paths";

const separator = { separator: true } as const;
const menu: readonly MenuItem[] = [
  { command: "explorer.newFile" },
  { command: "explorer.newFolder" },
  separator,
  { command: "explorer.cut" },
  { command: "explorer.copy" },
  { command: "explorer.paste" },
  separator,
  { command: "explorer.copyPath" },
  { command: "explorer.copyRelativePath" },
  separator,
  { command: "explorer.rename" },
  { command: "explorer.delete" },
];
interface Draft {
  kind: "file" | "dir" | "rename";
  parent: string;
  entry?: DirEntry;
}
interface Clipboard {
  entry: DirEntry;
  cut: boolean;
}
interface Options {
  host: HostConnection;
  root: string;
  separator: Separator;
  selected(): DirEntry | undefined;
  reveal(): void;
  expand(path: string): void;
  read(path: string, refresh?: boolean): Promise<void>;
  openFile(path: string): void;
  movePath(from: string, to: string): Promise<void>;
  deletedPath(path: string): void;
  focus(path?: string): void;
}

export function useFileOperations(options: Options) {
  const [draft, setDraft] = useState<Draft>();
  const [error, setError] = useState<string>();
  const [clipboard, setClipboard] = useState<Clipboard>();
  const [dropTarget, setDropTarget] = useState<string>();
  const latest = useRef(options);
  const contents = useRef<Clipboard | undefined>(undefined);
  const dragged = useRef<DirEntry | undefined>(undefined);
  const hover = useRef<ReturnType<typeof setTimeout> | undefined>(undefined);
  const hoverPath = useRef<string | undefined>(undefined);
  const busy = useRef(false);
  useEffect(() => {
    latest.current = options;
  }, [options]);
  useEffect(() => () => clearTimeout(hover.current), []);

  function remember(value?: Clipboard) {
    contents.current = value;
    setClipboard(value);
  }

  function folder(options: Options, entry = options.selected()) {
    return entry?.kind === "dir"
      ? entry.path
      : entry
        ? parentPath(entry.path, options.separator)
        : options.root;
  }

  function begin(kind: Draft["kind"]) {
    const current = latest.current;
    const entry = current.selected();
    if (kind === "rename" && !entry) return;
    const parent =
      kind === "rename" && entry
        ? parentPath(entry.path, current.separator)
        : folder(current, entry);
    if (kind !== "rename") current.expand(parent);
    setError(undefined);
    setDraft({ kind, parent, entry });
  }

  async function move(entry: DirEntry, to: string) {
    const current = latest.current;
    const previous = current.selected()?.path;
    await current.movePath(entry.path, to);
    await Promise.all(
      [
        ...new Set([
          parentPath(entry.path, current.separator),
          parentPath(to, current.separator),
        ]),
      ].map((parent) => current.read(parent, true)),
    );
    if (current.selected()?.path === previous) current.focus(to);
  }

  async function remove() {
    const current = latest.current;
    const entry = current.selected();
    if (!entry) return;
    const name = `“${entry.name}”`;
    const action = await confirm({
      title: text("explorer.dialog.delete.title", {
        name: entry.name,
        contents: entry.kind === "dir" ? " and its contents" : "",
      }),
      body: null,
      actions: [
        { id: "trash", label: "Move to Trash", variant: "primary" },
        { id: "cancel", label: "Cancel" },
      ],
      cancelId: "cancel",
    });
    if (action !== "trash") return;
    try {
      await current.host.call("fs.delete", { path: entry.path });
    } catch (error) {
      if (HostError.from(error).code !== "unavailable") throw error;
      const permanent = await confirm({
        title: `The system trash is not available. Permanently delete ${name}? This cannot be undone.`,
        body: null,
        actions: [
          { id: "delete", label: "Delete Permanently", variant: "primary" },
          { id: "cancel", label: "Cancel" },
        ],
        cancelId: "cancel",
      });
      if (permanent !== "delete") return;
      await current.host.call("fs.delete", {
        path: entry.path,
        permanent: true,
      });
    }
    current.deletedPath(entry.path);
    if (contents.current?.entry.path === entry.path) remember();
    const parent = parentPath(entry.path, current.separator);
    await current.read(parent, true);
    current.focus(parent);
  }

  async function paste() {
    const current = latest.current;
    const item = contents.current;
    if (!item) return;
    const parent = folder(current);
    current.expand(parent);
    const base = item.entry.name;
    if (item.cut) {
      await move(item.entry, joinPath(parent, base, current.separator));
      if (contents.current === item) remember();
      return;
    }
    const { entries } = await current.host.call("fs.readDir", { path: parent });
    const existing = new Set(entries.map(({ name }) => name));
    for (let index = 0; ; index++) {
      const name = copyName(base, index, item.entry.kind === "dir");
      if (existing.has(name)) continue;
      try {
        await current.host.call("fs.copy", {
          from: item.entry.path,
          to: joinPath(parent, name, current.separator),
        });
        break;
      } catch (error) {
        if (HostError.from(error).code !== "already_exists") throw error;
      }
    }
    await current.read(parent, true);
  }

  useEffect(() => {
    const selected = () => !!latest.current.selected();
    const copy = (cut: boolean) => {
      const entry = latest.current.selected();
      if (entry) remember({ entry, cut });
    };
    const copyPath = async (relative: boolean) => {
      const current = latest.current;
      const path = current.selected()?.path ?? current.root;
      const prefix = joinPath(current.root, "", current.separator);
      if (!navigator.clipboard) throw new Error("Clipboard is unavailable");
      await navigator.clipboard.writeText(
        relative
          ? path === current.root
            ? "."
            : path.slice(prefix.length)
          : path,
      );
    };
    // Codeshare guests change files only with the edit permission.
    const editable = () => allowed("edit");
    const entries: Omit<Command, "category">[] = [
      {
        id: "explorer.newFile",
        title: "New File",
        when: editable,
        run: () => begin("file"),
      },
      {
        id: "explorer.newFolder",
        title: "New Folder",
        when: editable,
        run: () => begin("dir"),
      },
      {
        id: "explorer.rename",
        title: "Rename",
        when: () => selected() && editable(),
        run: () => begin("rename"),
      },
      {
        id: "explorer.delete",
        title: "Delete",
        when: () => selected() && editable(),
        run: remove,
      },
      {
        id: "explorer.cut",
        title: "Cut",
        when: () => selected() && editable(),
        run: () => copy(true),
      },
      {
        id: "explorer.copy",
        title: "Copy",
        when: selected,
        run: () => copy(false),
      },
      {
        id: "explorer.paste",
        title: "Paste",
        when: () => !!contents.current && editable(),
        run: paste,
      },
      {
        id: "explorer.copyPath",
        title: "Copy Path",
        run: () => copyPath(false),
      },
      {
        id: "explorer.copyRelativePath",
        title: "Copy Relative Path",
        run: () => copyPath(true),
      },
      {
        id: "explorer.revealActiveFile",
        title: "Reveal Active File",
        run: () => latest.current.reveal(),
      },
    ];
    const stops = entries.map((command) =>
      registerCommand({
        ...command,
        category: "Explorer",
        async run() {
          try {
            await command.run();
          } catch (error) {
            showError(error);
          }
        },
      }),
    );
    return () => stops.forEach((stop) => stop());
    // Commands are registered once per Explorer. Their callbacks use the latest tree and bridge.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  async function commit(name: string) {
    if (!draft || busy.current) return;
    const invalid = validateInlineName(name, draft.kind === "rename");
    if (invalid) {
      setError(invalid);
      return;
    }
    busy.current = true;
    const current = latest.current;
    const target = joinPath(
      draft.parent,
      name.replaceAll("/", current.separator),
      current.separator,
    );
    try {
      if (draft.kind === "rename" && draft.entry) {
        if (draft.entry.path !== target) await move(draft.entry, target);
      } else if (draft.kind === "dir") {
        await current.host.call("fs.createDir", { path: target });
      } else {
        const destination = parentPath(target, current.separator);
        if (destination !== draft.parent) {
          try {
            await current.host.call("fs.createDir", { path: destination });
          } catch (error) {
            if (HostError.from(error).code !== "already_exists") throw error;
          }
        }
        await current.host.call("fs.createFile", { path: target });
      }
      setDraft(undefined);
      await current.read(draft.parent, true);
      if (draft.kind === "file") current.openFile(target);
      if (draft.kind === "dir") current.focus(target);
    } catch (error) {
      setError(
        HostError.from(error).code === "already_exists"
          ? "That name already exists."
          : HostError.from(error).message,
      );
    } finally {
      busy.current = false;
    }
  }

  function cancel() {
    if (busy.current) return;
    setDraft(undefined);
    setError(undefined);
  }

  function clearDrop() {
    clearTimeout(hover.current);
    hoverPath.current = undefined;
    setDropTarget(undefined);
  }

  function validDrop(target: string) {
    const item = dragged.current;
    const { separator } = latest.current;
    return (
      !!item &&
      target !== item.path &&
      target !== parentPath(item.path, separator) &&
      !target.startsWith(joinPath(item.path, "", separator))
    );
  }

  return {
    draft,
    error,
    commit,
    cancel,
    dropTarget,
    cutPath: clipboard?.cut ? clipboard.entry.path : undefined,
    cancelCut() {
      if (contents.current?.cut) remember();
    },
    menu(at: { x: number; y: number } | { anchor: HTMLElement }) {
      showMenu(at, menu);
    },
    startDrag(entry: DirEntry) {
      dragged.current = entry;
    },
    stopDrag() {
      dragged.current = undefined;
      clearDrop();
    },
    hover(target: string) {
      if (!validDrop(target)) {
        clearDrop();
        return false;
      }
      if (hoverPath.current !== target) {
        clearDrop();
        hoverPath.current = target;
        setDropTarget(target);
        hover.current = setTimeout(() => latest.current.expand(target), 600);
      }
      return true;
    },
    leaveDrag: clearDrop,
    async drop(target: string) {
      const item = dragged.current;
      const valid = validDrop(target);
      dragged.current = undefined;
      clearDrop();
      if (item && valid) {
        try {
          await move(
            item,
            joinPath(target, item.name, latest.current.separator),
          );
        } catch (error) {
          showError(error);
        }
      }
    },
  };
}
