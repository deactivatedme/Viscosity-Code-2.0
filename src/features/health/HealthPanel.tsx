import { useEffect, useState } from "react";
import { create } from "zustand";
import { Button } from "../../design/primitives/controls";
import type { HealthOverview } from "../../protocol/generated/HealthOverview";
import type { HealthResult } from "../../protocol/generated/HealthResult";
import type { EditorSession } from "../editor/EditorSession";
import { useEnvironment } from "../environments/settings";
import { settingsStore } from "../settings/settingsStore";
import { registerCommand, runCommand } from "../../shell/commands";
import { showError } from "../../shell/toasts";
import { useAction } from "../../shell/useAction";
import styles from "./health.module.css";

const health = create<{ overview?: HealthOverview }>(() => ({}));

export function connectHealth(editor: EditorSession) {
  const host = editor.connection,
    workspaceId = editor.workspace.id;
  let live = true;
  let ordinal = 0;
  function refresh() {
    const id = ++ordinal;
    void host
      .call("health.latest", { workspaceId })
      .then((overview) => {
        if (live && id === ordinal) health.setState({ overview });
      })
      .catch((error: unknown) => {
        if (live) showError(error);
      });
  }
  const events = [
    host.on("health.changed", (event) => {
      if (event.workspaceId === workspaceId) refresh();
    }),
    settingsStore.subscribe((state, previous) => {
      if (
        state.workspace["environments.active"] !==
          previous.workspace["environments.active"] ||
        state.user["environments.active"] !==
          previous.user["environments.active"] ||
        state.workspace["environments.profiles"] !==
          previous.workspace["environments.profiles"] ||
        state.user["environments.profiles"] !==
          previous.user["environments.profiles"]
      )
        refresh();
    }),
    registerCommand({
      id: "health.open",
      title: "Open Project Health",
      category: "Health",
      run: () => {
        refresh();
        editor.openUtility("health");
      },
    }),
    registerCommand({
      id: "environments.settings",
      title: "Open Environment Settings",
      category: "Environments",
      run: () => editor.openEnvironmentSettings(),
    }),
  ];
  refresh();
  return () => {
    live = false;
    events.forEach((stop) => stop());
    health.setState({ overview: undefined });
  };
}

export function HealthStatus() {
  const results = health((state) => state.overview?.results);
  const count =
    results?.filter(({ exitCode }) => exitCode != null && exitCode !== 0)
      .length ?? 0;
  return count ? (
    <button
      type="button"
      data-status-control=""
      title="Open Project Health"
      onClick={() => void runCommand("health.open")}
    >
      health: {count} failing
    </button>
  ) : null;
}

export function HealthPanel({ editor }: { editor: EditorSession }) {
  const profile = useEnvironment();
  const workspaceId = editor.workspace.id;
  const host = editor.connection;
  const checks =
    profile?.tasks?.filter(
      ({ kind }) => kind === "build" || kind === "test" || kind === "lint",
    ) ?? [];
  const overview = health((state) => state.overview);
  const [history, setHistory] = useState<HealthResult[]>([]);
  const [running, setRunning] = useState(false);
  useEffect(() => {
    let live = true;
    const refresh = () => {
      void host
        .call("health.history", { workspaceId, limit: 2000 })
        .then((results) => {
          if (live) setHistory(results);
        })
        .catch((error: unknown) => {
          if (live) showError(error);
        });
    };
    const stop = host.on("health.changed", (event) => {
      if (event.workspaceId === workspaceId) refresh();
    });
    refresh();
    return () => {
      live = false;
      stop();
    };
  }, [host, workspaceId]);

  async function run(ids?: string[]) {
    if (running) return;
    setRunning(true);
    try {
      await host.call("health.run", { workspaceId, taskIds: ids });
    } catch (error) {
      showError(error);
    } finally {
      setRunning(false);
    }
  }

  const runAll = useAction(
    "health.runAll",
    "Run All Health Checks",
    "Health",
    () => run(),
    running || !checks.length,
  );
  return (
    <section className={styles.view} aria-label="Project Health">
      <header>
        <h2>Project Health</h2>
        <Button
          variant="primary"
          onClick={runAll}
          disabled={!checks.length || running}
        >
          {running ? "Running…" : "Run All"}
        </Button>
      </header>
      <dl className={styles.facts}>
        <dt>Changed files</dt>
        <dd>{overview?.facts.changedFiles ?? "Unavailable"}</dd>
        <dt>Ahead / behind</dt>
        <dd>
          {overview?.facts.ahead ?? "Unavailable"} /{" "}
          {overview?.facts.behind ?? "Unavailable"}
        </dd>
        <dt>Open missions</dt>
        <dd>{overview?.facts.openMissions ?? "Unavailable"}</dd>
      </dl>
      {!checks.length && (
        <div>
          <p>
            Health checks come from the active environment’s build, test and
            lint tasks.
          </p>
          <Button onClick={() => void runCommand("environments.settings")}>
            Open Environments
          </Button>
        </div>
      )}
      {checks.map((check) => {
        const results = history
          .filter(
            (item) =>
              item.taskId === check.id &&
              JSON.stringify(item.argv) === JSON.stringify(check.argv),
          )
          .slice(0, 20);
        return (
          <Check
            key={check.id}
            label={check.label}
            id={check.id}
            results={results}
            busy={running}
            run={() => run([check.id])}
          />
        );
      })}
    </section>
  );
}

function Check({
  label,
  id,
  results,
  busy,
  run,
}: {
  label: string;
  id: string;
  results: HealthResult[];
  busy: boolean;
  run(): Promise<void>;
}) {
  const latest = results[0];
  const state = !latest
    ? "No runs"
    : latest.exitCode === null
      ? "Unavailable"
      : latest.exitCode === 0
        ? "Passed"
        : "Failed";
  const trigger = latest?.trigger === "agent_turn" ? "Agent turn" : "Manual";
  const action = useAction(
    `health.run:${id}`,
    "Run Health Check",
    "Health",
    run,
    busy,
  );
  return (
    <article className={styles.check} aria-label={label}>
      <header>
        <strong>{label}</strong>
        <span data-status={state}>{state}</span>
        <Button onClick={action} size="sm" disabled={busy}>
          Run
        </Button>
      </header>
      {latest && (
        <>
          <p>
            {latest.exitCode === null
              ? "Exit code unavailable"
              : `Exit ${latest.exitCode}`}{" "}
            · {latest.durationMs} ms ·{" "}
            {new Date(latest.startedAt).toLocaleString()} · {trigger}
          </p>
          <div className={styles.history} aria-label={`${label} history`}>
            {results
              .slice()
              .reverse()
              .map((item) => (
                <span
                  key={item.id}
                  tabIndex={0}
                  title={`${new Date(item.startedAt).toLocaleString()} · exit ${item.exitCode ?? "Unavailable"} · ${item.durationMs} ms`}
                  data-status={
                    item.exitCode === null
                      ? "Unavailable"
                      : item.exitCode === 0
                        ? "Passed"
                        : "Failed"
                  }
                />
              ))}
          </div>
          {latest.outputTail && (
            <details>
              <summary>Output tail</summary>
              <pre>{latest.outputTail}</pre>
            </details>
          )}
        </>
      )}
    </article>
  );
}
