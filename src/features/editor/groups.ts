import { describeTab, tabKey } from "./tabs";
export interface Group {
  id: string;
  tabs: string[];
  activePath: string | null;
}

export interface Groups {
  groups: Group[];
  sizes: number[];
  activeGroupId: string;
  closed: string[];
}

export const DIFF_PREFIX = "diff:";
export const isDiff = (path: string) =>
  path.startsWith(DIFF_PREFIX) ||
  path.startsWith("git-diff:") ||
  path.startsWith("ref-diff:") ||
  path === "mission-new:";
export const fileName = (path: string) =>
  path.split(path.startsWith("/") ? "/" : /[\\/]/).at(-1) || path;

export function newGroups(id = "main"): Groups {
  return {
    groups: [{ id, tabs: [], activePath: null }],
    sizes: [1],
    activeGroupId: id,
    closed: [],
  };
}

export function activeGroup(layout: Groups) {
  return (
    layout.groups.find(({ id }) => id === layout.activeGroupId) ??
    layout.groups[0]
  );
}

export function selectTab(
  layout: Groups,
  id: string,
  path: string,
  activate = true,
): Groups {
  const groups = layout.groups.map((group) => {
    if (group.id !== id) return group;
    return {
      ...group,
      tabs: group.tabs.includes(path) ? group.tabs : [...group.tabs, path],
      activePath: activate || !group.activePath ? path : group.activePath,
    };
  });
  return {
    ...layout,
    groups,
    activeGroupId: activate ? id : layout.activeGroupId,
  };
}

export function removeTab(
  layout: Groups,
  id: string,
  path: string,
  remember = true,
): Groups {
  if (!layout.groups.find((group) => group.id === id)?.tabs.includes(path))
    return layout;
  const groups = layout.groups.map((group) => {
    if (group.id !== id) return group;
    const index = group.tabs.indexOf(path);
    const tabs = group.tabs.filter((item) => item !== path);
    return {
      ...group,
      tabs,
      activePath:
        group.activePath === path
          ? (tabs[Math.min(index, tabs.length - 1)] ?? null)
          : group.activePath,
    };
  });
  const closed =
    !remember || isDiff(path)
      ? layout.closed
      : [...layout.closed.filter((item) => item !== path), path].slice(-20);
  const index = groups.findIndex((group) => group.id === id);
  if (groups.length === 1 || groups[index].tabs.length)
    return { ...layout, groups, closed };

  const sizes = [...layout.sizes];
  const [width] = sizes.splice(index, 1);
  const remaining = groups.filter((group) => group.id !== id);
  const neighbor = Math.max(0, index - 1);
  sizes[neighbor] += width;
  return {
    groups: remaining,
    sizes,
    activeGroupId:
      layout.activeGroupId === id
        ? remaining[neighbor].id
        : layout.activeGroupId,
    closed,
  };
}

export function splitRight(layout: Groups, id: string): Groups {
  const group = activeGroup(layout);
  if (!group.activePath) return layout;
  const index = layout.groups.indexOf(group);
  const groups = [...layout.groups];
  groups.splice(index + 1, 0, {
    id,
    tabs: [group.activePath],
    activePath: group.activePath,
  });
  const sizes = [...layout.sizes];
  const half = sizes[index] / 2;
  sizes.splice(index, 1, half, half);
  return { ...layout, groups, sizes, activeGroupId: id };
}

export function cycleTabs(layout: Groups, step: 1 | -1): Groups {
  const group = activeGroup(layout);
  if (!group.activePath) return layout;
  const index = group.tabs.indexOf(group.activePath);
  return selectTab(
    layout,
    group.id,
    group.tabs[(index + step + group.tabs.length) % group.tabs.length],
  );
}

export function reopenClosed(layout: Groups): Groups {
  const path = layout.closed.at(-1);
  return path
    ? selectTab(
        { ...layout, closed: layout.closed.slice(0, -1) },
        layout.activeGroupId,
        path,
      )
    : layout;
}

export function serializeGroups(layout: Groups) {
  return {
    groups: layout.groups.map((group) => {
      const tabs = group.tabs.filter((path) => !isDiff(path));
      return {
        ...group,
        tabs: tabs.map(describeTab),
        activePath:
          group.activePath && tabs.includes(group.activePath)
            ? group.activePath
            : (tabs[0] ?? null),
      };
    }),
    sizes: layout.sizes,
    activeGroupId: layout.activeGroupId,
  };
}

function record(value: unknown): Record<string, unknown> {
  return value && typeof value === "object"
    ? (value as Record<string, unknown>)
    : {};
}

export function restoreGroups(
  value: unknown,
  contains: (path: string) => boolean,
): Groups {
  const source = record(value);
  if (!Array.isArray(source.groups)) return newGroups();
  const ids = new Set<string>();
  const groups: Group[] = [];
  for (const entry of source.groups) {
    const { id, tabs, activePath } = record(entry);
    if (typeof id !== "string" || ids.has(id) || !Array.isArray(tabs)) continue;
    ids.add(id);
    const paths = Array.from(
      new Set(
        tabs.flatMap((tab: unknown) => {
          const { kind, path } =
            typeof tab === "string" ? describeTab(tab) : record(tab);
          if (
            (kind === "settings" ||
              kind === "stack" ||
              kind === "theme-studio" ||
              kind === "stats-card" ||
              kind === "health" ||
              kind === "architecture-map" ||
              kind === "project-memory" ||
              kind === "workflows" ||
              kind === "dashboard" ||
              kind === "devin") &&
            path === ""
          )
            return [tabKey(kind, "")];
          if (
            kind === "mission" &&
            typeof path === "string" &&
            /^[a-f0-9-]{36}$/.test(path)
          )
            return [tabKey("mission", path)];
          return (kind === "text" ||
            kind === "image" ||
            kind === "markdown-preview") &&
            typeof path === "string" &&
            contains(path)
            ? [tabKey(kind, path)]
            : [];
        }),
      ),
    );
    groups.push({
      id,
      tabs: paths,
      activePath:
        typeof activePath === "string" && paths.includes(activePath)
          ? activePath
          : (paths[0] ?? null),
    });
  }
  if (!groups.length) return newGroups();
  const sizes =
    Array.isArray(source.sizes) &&
    source.sizes.length === groups.length &&
    source.sizes.every(
      (size: unknown) =>
        typeof size === "number" && Number.isFinite(size) && size > 0,
    )
      ? (source.sizes as number[])
      : groups.map(() => 1);
  return {
    groups,
    sizes,
    activeGroupId:
      groups.find(({ id }) => id === source.activeGroupId)?.id ?? groups[0].id,
    closed: [],
  };
}
