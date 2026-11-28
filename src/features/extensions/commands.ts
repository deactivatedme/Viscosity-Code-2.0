import type { HostConnection } from "../../host/connection";
import type { AgentUI } from "../agents/AgentUI";
import { agentStore } from "../agents/AgentUI";
import type { EditorSession } from "../editor/EditorSession";
import { openWebUrl } from "../editor/openWebUrl";
import { appendOutput, showOutput } from "../lsp/store";
import { getSetting, setSetting } from "../settings/settingsStore";
import {
  listCommands,
  registerCommand,
  runCommand,
} from "../../shell/commands";
import { showError } from "../../shell/toasts";
import { extensions } from "./contributions";

export function registerContributedCommands(
  host: HostConnection,
  getEditor: () => EditorSession | undefined,
  getAgent: () => AgentUI | undefined,
) {
  let stops: (() => void)[] = [];
  function refresh() {
    stops.forEach((stop) => stop());
    stops = [];
    const known = new Set(listCommands().map(({ id }) => id));
    for (const extension of extensions.getState().manifests) {
      for (const { id, title, category, run } of extension.contributes
        .commands) {
        if (known.has(id)) continue;
        known.add(id);
        stops.push(
          registerCommand({
            id,
            title,
            category: `${category} · ${extension.name}`,
            when: () => run.type === "openUrl" || !!getEditor(),
            async run() {
              try {
                if (run.type === "openUrl")
                  return await openWebUrl(host, run.url);
                const editor = getEditor();
                if (!editor) return;
                if (run.type === "task") {
                  showOutput("Tasks");
                  appendOutput("Tasks", `\n${extension.name} · ${title}\n`);
                  await host.call("tasks.run", {
                    workspaceId: editor.workspace.id,
                    argv: run.argv,
                  });
                  return;
                }
                const agent = getAgent();
                if (!agent) return;
                const selected = editor.agentContext(true);
                const selection =
                  selected?.kind === "selection" ? selected.text : "";
                const file =
                  editor
                    .agentContext(false)
                    ?.path.slice(editor.workspace.rootPath.length + 1) ?? "";
                const draft = run.template.replace(
                  /\{\{(selection|file)\}\}/g,
                  (_match, variable: string) =>
                    variable === "selection" ? selection : file,
                );
                await runCommand("view.showAgents");
                if (getSetting("layout.mode") === "ide") {
                  if (!agentStore.getState().selected) await agent.create();
                  if (!agentStore.getState().selected) return;
                  await setSetting("layout.agentPanelVisible", true);
                }
                agentStore.setState({ preparedDraft: { text: draft } });
              } catch (error) {
                showError(error);
              }
            },
          }),
        );
      }
    }
  }
  refresh();
  const stop = extensions.subscribe(refresh);
  return () => {
    stop();
    stops.forEach((dispose) => dispose());
  };
}
