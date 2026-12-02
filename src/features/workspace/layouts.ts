import type { JsonValue } from "../../protocol/generated/serde_json/JsonValue";
import { objectState } from "./workspaceState";

/** What a named layout restores: pane sizes, visible panels and the active views. */
export type SavedLayout = {
  sidebarWidth: number;
  sidebarCollapsed: boolean;
  agentPanelWidth: number;
  agentPanelVisible: boolean;
  /** The sidebar view (explorer, search, git, agents, ...). */
  sidebarView: string;
  terminalVisible: boolean;
  /** The bottom panel's tab other than the terminal, if one is open. */
  bottomPanel: "problems" | "output" | "tests" | null;
};

/** Workspace state key holding the named layouts of a workspace. */
export const LAYOUTS_KEY = "layouts";

function layout(value: JsonValue | undefined): SavedLayout | undefined {
  const item = objectState(value);
  const number = (key: string) =>
    typeof item[key] === "number" ? item[key] : undefined;
  const flag = (key: string) =>
    typeof item[key] === "boolean" ? item[key] : undefined;
  const sidebarWidth = number("sidebarWidth");
  const agentPanelWidth = number("agentPanelWidth");
  const sidebarCollapsed = flag("sidebarCollapsed");
  const agentPanelVisible = flag("agentPanelVisible");
  const terminalVisible = flag("terminalVisible");
  const sidebarView = item.sidebarView;
  const bottomPanel = item.bottomPanel;
  if (
    sidebarWidth === undefined ||
    agentPanelWidth === undefined ||
    sidebarCollapsed === undefined ||
    agentPanelVisible === undefined ||
    terminalVisible === undefined ||
    typeof sidebarView !== "string" ||
    !(
      bottomPanel === null ||
      bottomPanel === "problems" ||
      bottomPanel === "output" ||
      bottomPanel === "tests"
    )
  )
    return undefined;
  return {
    sidebarWidth,
    sidebarCollapsed,
    agentPanelWidth,
    agentPanelVisible,
    sidebarView,
    terminalVisible,
    bottomPanel,
  };
}

/** The readable layouts stored in a workspace's state, by name; damaged entries are skipped. */
export function readLayouts(state: unknown): Record<string, SavedLayout> {
  return Object.fromEntries(
    Object.entries(objectState(objectState(state)[LAYOUTS_KEY])).flatMap(
      ([name, value]) => {
        const item = layout(value);
        return item ? [[name, item]] : [];
      },
    ),
  );
}

export function withLayout(
  layouts: Record<string, SavedLayout>,
  name: string,
  item: SavedLayout,
): Record<string, SavedLayout> {
  return { ...layouts, [name]: item };
}

export function withoutLayout(
  layouts: Record<string, SavedLayout>,
  name: string,
): Record<string, SavedLayout> {
  return Object.fromEntries(
    Object.entries(layouts).filter(([key]) => key !== name),
  );
}
