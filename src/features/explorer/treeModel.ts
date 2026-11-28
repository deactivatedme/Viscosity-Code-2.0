import type { DirEntry } from "../../protocol/generated/DirEntry";
import type { FsChange } from "../../protocol/generated/FsChange";

export interface TreeModel {
  root: string;
  separator: "/" | "\\";
  children: ReadonlyMap<string, readonly DirEntry[]>;
  expanded: ReadonlySet<string>;
  selected: string | null;
}

export interface TreeRow {
  entry: DirEntry;
  parent: string;
  depth: number;
  position: number;
  siblings: number;
}

export function newTree(
  root: string,
  expanded: string[],
  separator: TreeModel["separator"],
): TreeModel {
  return {
    root,
    separator,
    children: new Map(),
    expanded: new Set(expanded),
    selected: null,
  };
}

export function toggleDirectory(model: TreeModel, path: string): TreeModel {
  const expanded = new Set(model.expanded);
  if (expanded.has(path)) expanded.delete(path);
  else expanded.add(path);
  return { ...model, expanded };
}

export function collapseAll(model: TreeModel): TreeModel {
  return { ...model, expanded: new Set() };
}

export function visibleRows(model: TreeModel): TreeRow[] {
  const rows: TreeRow[] = [];
  function append(parent: string, depth: number) {
    const entries = model.children.get(parent) ?? [];
    entries.forEach((entry, index) => {
      rows.push({
        entry,
        parent,
        depth,
        position: index + 1,
        siblings: entries.length,
      });
      if (entry.kind === "dir" && model.expanded.has(entry.path))
        append(entry.path, depth + 1);
    });
  }
  append(model.root, 0);
  return rows;
}

function prefix(directory: string, separator: TreeModel["separator"]) {
  return directory.endsWith(separator) ? directory : directory + separator;
}

export function applyRead(
  model: TreeModel,
  directory: string,
  entries: DirEntry[],
): TreeModel {
  const children = new Map(model.children);
  children.set(directory, entries);
  const previous = model.children.get(directory);
  const current = new Map(entries.map((entry) => [entry.path, entry.kind]));
  const removed =
    previous?.filter((entry) => current.get(entry.path) !== entry.kind) ?? [];
  if (removed.length === 0) return { ...model, children };

  const paths = new Set(removed.map(({ path }) => path));
  const descendants = removed
    .filter((entry) => entry.kind === "dir")
    .map(({ path }) => prefix(path, model.separator));
  const wasRemoved = (path: string) =>
    paths.has(path) || descendants.some((start) => path.startsWith(start));
  for (const path of children.keys())
    if (wasRemoved(path)) children.delete(path);

  return {
    ...model,
    children,
    expanded: new Set([...model.expanded].filter((path) => !wasRemoved(path))),
    selected:
      model.selected && wasRemoved(model.selected) ? null : model.selected,
  };
}

export function affectedParents(
  model: TreeModel,
  changes: FsChange[],
): string[] {
  const affected = new Set<string>();
  for (const { path } of changes) {
    const last = path.lastIndexOf(model.separator);
    if (last < 0) continue;
    const parent = path.slice(0, last);
    const rootedParent = path.slice(0, last + 1);
    if (parent === model.root || rootedParent === model.root)
      affected.add(model.root);
    else if (model.children.has(parent)) affected.add(parent);
  }
  return [...affected];
}
