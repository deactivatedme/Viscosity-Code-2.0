import { pick } from "../../design/primitives/QuickPick";
import { registerCommand, runCommand } from "../../shell/commands";
import { showError, showToast } from "../../shell/toasts";
import type { HostConnection } from "../../host/connection";
import type { EnvironmentTask } from "../../protocol/generated/EnvironmentTask";
import { appendOutput, showOutput } from "../lsp/store";
import {
  setSetting,
  settingsStore,
  useSetting,
} from "../settings/settingsStore";
import { activeEnvironment, readProfiles, useEnvironment } from "./settings";

export function connectTasks(host: HostConnection, workspaceId: string) {
  const active = new Map<string, string>();
  const exited = new Set<string>();
  async function run(task: EnvironmentTask) {
    const profile = activeEnvironment();
    showOutput("Tasks");
    appendOutput("Tasks", `\nRunning ${task.label}\n`);
    const { taskRunId } = await host.call("tasks.run", {
      workspaceId,
      argv: task.argv,
      cwd: task.cwd ?? profile?.cwd,
      env: profile?.env,
    });
    if (!exited.delete(taskRunId)) active.set(taskRunId, task.label);
  }
  const stops = [
    host.on("tasks.output", (event) => {
      if (event.workspaceId === workspaceId) appendOutput("Tasks", event.text);
    }),
    // Task output has no cursor to refetch from: say that part of it is missing.
    host.on("host.eventsLost", () => {
      if (active.size)
        appendOutput(
          "Tasks",
          "\n[Some task output was not delivered to this window.]\n",
        );
    }),
    host.on("tasks.exit", (event) => {
      if (event.workspaceId !== workspaceId) return;
      const label = active.get(event.taskRunId);
      if (!active.delete(event.taskRunId)) {
        exited.add(event.taskRunId);
        if (exited.size > 100)
          exited.delete(exited.values().next().value ?? "");
      }
      const summary = `${label ?? "Task"} ${event.exitCode === null ? "terminated" : `exited with code ${event.exitCode}`} · ${event.durationMs} ms`;
      appendOutput("Tasks", "\n" + summary + "\n");
      showToast(summary, { kind: event.exitCode === 0 ? "info" : "error" });
    }),
    registerCommand({
      id: "tasks.run",
      title: "Run Task…",
      category: "Tasks",
      when: () => !!activeEnvironment()?.tasks?.length,
      async run() {
        const items = activeEnvironment()?.tasks ?? [];
        const task = await pick({
          placeholder: "Run Task",
          items: items.map((item) => ({
            id: item.id,
            label: item.label,
            description: item.argv.join(" "),
            value: item,
          })),
        });
        if (task) await run(task).catch(showError);
      },
    }),
    ...(["test", "build"] as const).map((kind) =>
      registerCommand({
        id: kind === "test" ? "tasks.runTest" : "tasks.runBuild",
        title: kind === "test" ? "Run Test Task" : "Run Build Task",
        category: "Tasks",
        when: () =>
          !!activeEnvironment()?.tasks?.some((task) => task.kind === kind),
        async run() {
          const task = activeEnvironment()?.tasks?.find(
            (task) => task.kind === kind,
          );
          if (task) await run(task).catch(showError);
        },
      }),
    ),
    registerCommand({
      id: "tasks.cancel",
      title: "Cancel Task…",
      category: "Tasks",
      when: () => !!active.size,
      async run() {
        const id = await pick({
          placeholder: "Cancel Task",
          items: [...active].map(([id, label]) => ({ id, label, value: id })),
        });
        if (id)
          await host.call("tasks.cancel", { taskRunId: id }).catch(showError);
      },
    }),
    registerCommand({
      id: "environments.switch",
      title: "Switch Environment…",
      category: "Environments",
      when: () =>
        !!readProfiles(
          settingsStore.getState().workspace["environments.profiles"] ??
            settingsStore.getState().user["environments.profiles"],
        ).length,
      async run() {
        const settings = settingsStore.getState();
        const profiles = readProfiles(
          settings.workspace["environments.profiles"] ??
            settings.user["environments.profiles"],
        );
        const selected = await pick({
          placeholder: "Switch Environment",
          items: [
            { id: "none", label: "No active profile", value: "" },
            ...profiles.map(({ id, name }) => ({ id, label: name, value: id })),
          ],
        });
        if (selected !== undefined)
          await setSetting(
            "environments.active",
            selected,
            settings.workspaceScope ?? "user",
          );
      },
    }),
  ];
  return () => stops.forEach((stop) => stop());
}

export function EnvironmentStatus() {
  const active = useEnvironment();
  const profiles = readProfiles(useSetting("environments.profiles"));
  return profiles.length ? (
    <button
      type="button"
      data-status-control=""
      title="Switch Environment"
      onClick={() => void runCommand("environments.switch")}
    >
      env: {active?.name ?? "None"}
    </button>
  ) : null;
}
