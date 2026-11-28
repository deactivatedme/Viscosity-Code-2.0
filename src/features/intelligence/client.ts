import { create } from "zustand";
import { pick } from "../../design/primitives/QuickPick";
import { registerCommand } from "../../shell/commands";
import { showError } from "../../shell/toasts";
import type { EditorSession } from "../editor/EditorSession";
import type { IndexProgress } from "../../protocol/generated/IndexProgress";
import type { IndexStatus } from "../../protocol/generated/IndexStatus";
import type { IndexSymbol } from "../../protocol/generated/IndexSymbol";

export const intelligence = create<{
  status?: IndexStatus;
  progress?: IndexProgress;
  dependencyPath?: string;
}>(() => ({}));

export function revealSymbol(editor: EditorSession, symbol: IndexSymbol) {
  editor.revealMatch(
    symbol.path,
    symbol.startLine,
    symbol.startCol,
    symbol.endCol,
    true,
  );
}

export function connectIntelligence(editor: EditorSession) {
  const host = editor.connection;
  const workspaceId = editor.workspace.id;
  let active = true;
  let request = 0;
  async function refresh() {
    const sequence = ++request;
    const status = await host.call("index.status", { workspaceId });
    if (active && sequence === request) intelligence.setState({ status });
  }
  const stops = [
    host.on("index.progress", (event) => {
      if (event.workspaceId !== workspaceId) return;
      intelligence.setState({ progress: event });
      if (["scanning", "idle", "error"].includes(event.phase))
        void refresh().catch(showError);
    }),
    host.on("settings.changed", ({ key }) => {
      if (key.startsWith("index.")) void refresh().catch(showError);
    }),
    registerCommand({
      id: "index.rebuild",
      title: "Rebuild Project Index",
      category: "Project Intelligence",
      when: () => intelligence.getState().status?.state !== "disabled",
      run: () =>
        host
          .call("index.rebuild", { workspaceId })
          .then(() => refresh())
          .catch(showError),
    }),
    registerCommand({
      id: "workspace.gotoSymbol",
      title: "Go to Workspace Symbol",
      category: "Project Intelligence",
      when: () => intelligence.getState().status?.state !== "disabled",
      async run() {
        const selected = await pick({
          placeholder: "Go to Workspace Symbol",
          items: [],
          provide: async (query) =>
            (await host.call("index.symbols", { workspaceId, query })).map(
              (symbol) => ({
                id: `${symbol.path}:${symbol.startLine}:${symbol.startCol}`,
                label: symbol.name,
                description: symbol.path.slice(
                  editor.workspace.rootPath.length + 1,
                ),
                value: symbol,
              }),
            ),
        });
        if (selected && active) revealSymbol(editor, selected);
      },
    }),
    registerCommand({
      id: "intelligence.openMap",
      title: "Open Architecture Map",
      category: "Project Intelligence",
      run: () => editor.openUtility("architecture-map"),
    }),
    registerCommand({
      id: "intelligence.openMemory",
      title: "Open Project Memory",
      category: "Project Intelligence",
      run: () => editor.openUtility("project-memory"),
    }),
    registerCommand({
      id: "intelligence.showDependencies",
      title: "Show File Dependencies",
      category: "Project Intelligence",
      when: () => !!editor.activeDocument,
      run: () =>
        intelligence.setState({ dependencyPath: editor.activeDocument?.path }),
    }),
  ];
  void refresh().catch(showError);
  return () => {
    active = false;
    stops.forEach((stop) => stop());
    intelligence.setState({
      status: undefined,
      progress: undefined,
      dependencyPath: undefined,
    });
  };
}
