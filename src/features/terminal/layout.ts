import type { PtyInfo } from "../../protocol/generated/PtyInfo";

export interface TerminalTab {
  id: string;
  name: string;
  renamed: boolean;
  panes: string[];
  activePaneId: string;
  sizes: number[];
}

export interface TerminalLayout {
  tabs: TerminalTab[];
  activeTabId: string | null;
}

export const emptyLayout = (): TerminalLayout => ({
  tabs: [],
  activeTabId: null,
});
export const activeTab = (layout: TerminalLayout) =>
  layout.tabs.find(({ id }) => id === layout.activeTabId);

export function addTab(
  layout: TerminalLayout,
  session: Pick<PtyInfo, "ptyId" | "name">,
  activate = true,
): TerminalLayout {
  const { ptyId, name } = session;
  const tab = {
    id: ptyId,
    name,
    renamed: false,
    panes: [ptyId],
    activePaneId: ptyId,
    sizes: [1],
  };
  return {
    tabs: [...layout.tabs, tab],
    activeTabId: activate ? ptyId : (layout.activeTabId ?? ptyId),
  };
}

export function selectTab(
  layout: TerminalLayout,
  id: string,
  pane?: string,
): TerminalLayout {
  if (!layout.tabs.some((tab) => tab.id === id)) return layout;
  const tabs = pane
    ? layout.tabs.map((tab) =>
        tab.id === id && tab.panes.includes(pane) && pane !== tab.activePaneId
          ? { ...tab, activePaneId: pane }
          : tab,
      )
    : layout.tabs;
  if (
    layout.activeTabId === id &&
    tabs.every((tab, index) => tab === layout.tabs[index])
  )
    return layout;
  return { tabs, activeTabId: id };
}

export function splitPane(
  layout: TerminalLayout,
  tabId: string,
  from: string,
  ptyId: string,
): TerminalLayout {
  const tabs = layout.tabs.map((tab) => {
    const index = tab.panes.indexOf(from);
    if (tab.id !== tabId || index === -1) return tab;
    const panes = [...tab.panes];
    panes.splice(index + 1, 0, ptyId);
    const sizes = [...tab.sizes];
    const half = sizes[index] / 2;
    sizes.splice(index, 1, half, half);
    return { ...tab, panes, sizes, activePaneId: ptyId };
  });
  return { tabs, activeTabId: tabId };
}

export function closePane(
  layout: TerminalLayout,
  ptyId: string,
): TerminalLayout {
  const index = layout.tabs.findIndex((tab) => tab.panes.includes(ptyId));
  if (index < 0) return layout;
  const tab = layout.tabs[index];
  const paneIndex = tab.panes.indexOf(ptyId);
  const tabs = [...layout.tabs];
  if (tab.panes.length === 1) {
    tabs.splice(index, 1);
    return {
      tabs,
      activeTabId:
        layout.activeTabId !== tab.id
          ? layout.activeTabId
          : (tabs[Math.min(index, tabs.length - 1)]?.id ?? null),
    };
  }
  const panes = tab.panes.filter((id) => id !== ptyId);
  const sizes = [...tab.sizes];
  const [removed] = sizes.splice(paneIndex, 1);
  sizes[Math.max(0, paneIndex - 1)] += removed;
  tabs[index] = {
    ...tab,
    panes,
    sizes,
    activePaneId:
      tab.activePaneId !== ptyId
        ? tab.activePaneId
        : panes[Math.min(paneIndex, panes.length - 1)],
  };
  return { ...layout, tabs };
}

export function renameTab(
  layout: TerminalLayout,
  id: string,
  name: string,
  manual = true,
): TerminalLayout {
  const label = name.trim();
  if (!label) return layout;
  const tabs = layout.tabs.map((tab) =>
    tab.id === id &&
    (manual || !tab.renamed) &&
    (tab.name !== label || tab.renamed !== manual)
      ? { ...tab, name: label, renamed: manual }
      : tab,
  );
  return tabs.every((tab, index) => tab === layout.tabs[index])
    ? layout
    : { ...layout, tabs };
}

export function cycleTab(layout: TerminalLayout, step: -1 | 1): TerminalLayout {
  if (!layout.tabs.length) return layout;
  const index = layout.tabs.findIndex((tab) => tab.id === layout.activeTabId);
  return selectTab(
    layout,
    layout.tabs[(index + step + layout.tabs.length) % layout.tabs.length].id,
  );
}

export function serializeLayout(layout: TerminalLayout) {
  return {
    ...layout,
    tabs: layout.tabs.map((tab) => ({
      ...tab,
      panes: tab.panes.map((ptyId) => ({ ptyId })),
    })),
  };
}

function record(value: unknown): Record<string, unknown> {
  return value !== null && typeof value === "object"
    ? (value as Record<string, unknown>)
    : {};
}

export function restoreLayout(
  value: unknown,
  sessions: Pick<PtyInfo, "ptyId" | "name">[],
): TerminalLayout {
  const source = record(value);
  const live = new Map(sessions.map((session) => [session.ptyId, session]));
  const used = new Set<string>();
  const ids = new Set<string>();
  let layout = emptyLayout();
  if (Array.isArray(source.tabs)) {
    for (const item of source.tabs) {
      const {
        id,
        name,
        panes: input,
        sizes: inputSizes,
        activePaneId,
        renamed,
      } = record(item);
      if (typeof id !== "string" || ids.has(id) || !Array.isArray(input))
        continue;
      const panes: string[] = [];
      const sizes: number[] = [];
      input.forEach((pane: unknown, index: number) => {
        const { ptyId } = record(pane);
        if (typeof ptyId !== "string" || !live.has(ptyId) || used.has(ptyId))
          return;
        used.add(ptyId);
        panes.push(ptyId);
        const fraction: unknown = Array.isArray(inputSizes)
          ? inputSizes[index]
          : undefined;
        sizes.push(
          typeof fraction === "number" &&
            fraction > 0 &&
            Number.isFinite(fraction)
            ? fraction
            : 1,
        );
      });
      if (!panes.length) continue;
      ids.add(id);
      layout.tabs.push({
        id,
        panes,
        sizes,
        name:
          typeof name === "string" && name.trim()
            ? name
            : (live.get(panes[0])?.name ?? "Terminal"),
        renamed: renamed === true,
        activePaneId:
          typeof activePaneId === "string" && panes.includes(activePaneId)
            ? activePaneId
            : panes[0],
      });
    }
  }
  layout.activeTabId =
    layout.tabs.find(({ id }) => id === source.activeTabId)?.id ??
    layout.tabs[0]?.id ??
    null;
  for (const session of sessions) {
    if (!used.has(session.ptyId)) {
      if (ids.has(session.ptyId)) {
        const conflicting = layout.tabs.find((tab) => tab.id === session.ptyId);
        if (conflicting) {
          const replacement = conflicting.panes[0];
          if (layout.activeTabId === conflicting.id)
            layout.activeTabId = replacement;
          conflicting.id = replacement;
        }
      }
      layout = addTab(layout, session, false);
    }
  }
  return layout;
}
