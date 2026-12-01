import { useCallback, useEffect, useMemo, useState } from "react";
import { Button, TextInput } from "../../design/primitives/controls";
import { showError } from "../../shell/toasts";
import { useAction } from "../../shell/useAction";
import type { DaemonLog } from "../../protocol/generated/DaemonLog";
import type { OwnedProcess } from "../../protocol/generated/OwnedProcess";
import type { ServerProfile } from "../../protocol/generated/ServerProfile";
import type { ServerProject } from "../../protocol/generated/ServerProject";
import type { ServerTools } from "../../protocol/generated/ServerTools";
import type { SshDiagnostic } from "../../protocol/generated/SshDiagnostic";
import { asDiagnostic, LOCAL_HOST } from "./RemoteUI";
import type { RemoteUI } from "./RemoteUI";
import styles from "./remote.module.css";

type Props = { ui: RemoteUI; profile: ServerProfile; connectionId: string };
const unavailable = "Unavailable";
/** Rows shown of a list that has no fixed bound. */
const SHOWN = 200;

export function duration(seconds: number) {
  const days = Math.floor(seconds / 86_400);
  const hours = Math.floor((seconds % 86_400) / 3600);
  const minutes = Math.floor((seconds % 3600) / 60);
  return days ? `${days}d ${hours}h ${minutes}m` : `${hours}h ${minutes}m`;
}

/** Cause, detail and suggested fix of a failure, as text beside what failed. */
function Problem({ value }: { value: SshDiagnostic }) {
  return (
    <small>
      {value.summary}. {value.detail} {value.suggestion}
    </small>
  );
}

const kinds = { agent: "Agent CLI", runtime: "Runtime" };

export function Tools({ ui, profile, connectionId }: Props) {
  // undefined: being read; null: the probe failed (the cause is in the diagnostic panel).
  const [tools, setTools] = useState<ServerTools | null>();
  const detect = useCallback(async () => {
    setTools(undefined);
    try {
      setTools(
        await ui.guard(profile.id, () =>
          ui.host.call("servers.tools", { connectionId }),
        ),
      );
    } catch (error) {
      setTools(null);
      throw error;
    }
  }, [ui, profile.id, connectionId]);
  const refresh = useAction(
    `remote.tools:${profile.id}`,
    "Detect Server Tools",
    "Remote",
    detect,
  );
  useEffect(() => {
    let open = true;
    // Once the view is gone its connection has ended, which the state change already says.
    void detect().catch((error: unknown) => {
      if (open) showError(error);
    });
    return () => {
      open = false;
    };
  }, [detect]);
  return (
    <section aria-label="Server tools">
      <header>
        <h2>Agent CLIs and runtime dependencies</h2>
        <Button onClick={refresh}>Detect Again</Button>
      </header>
      {tools ? (
        <>
          <p>
            Read {new Date(tools.readAt).toLocaleString()}. Searched the login
            shell’s PATH and the usual user install directories (
            {tools.searchPath.length} directories). systemd user session:{" "}
            {tools.userSession === null
              ? unavailable
              : tools.userSession
                ? "Available"
                : "Not available"}
            .
          </p>
          <details>
            <summary>Directories searched</summary>
            <ol>
              {tools.searchPath.map((directory, index) => (
                // A PATH may name a directory twice.
                <li key={`${index}:${directory}`}>{directory}</li>
              ))}
            </ol>
          </details>
          <table>
            <thead>
              <tr>
                <th>Tool</th>
                <th>Kind</th>
                <th>Path</th>
                <th>Version</th>
              </tr>
            </thead>
            <tbody>
              {tools.tools.map((tool) => (
                <tr key={tool.name}>
                  <td>{tool.name}</td>
                  <td>{kinds[tool.kind]}</td>
                  <td>
                    {tool.path ?? "Not found"}
                    {tool.diagnostic && <Problem value={tool.diagnostic} />}
                  </td>
                  <td>{tool.path ? (tool.version ?? unavailable) : "—"}</td>
                </tr>
              ))}
            </tbody>
          </table>
        </>
      ) : (
        <p>{tools === null ? unavailable : "Detecting…"}</p>
      )}
    </section>
  );
}

const processKinds = {
  agent: "Agent turn",
  terminal: "Terminal",
  task: "Task",
  language_server: "Language server",
};

/** Where a list of owned processes comes from, and how one of them is stopped or restarted. */
type ProcessSource = {
  /** Distinguishes this list's commands from another list's. */
  id: string;
  /** "remote" or "local": names the list's region. */
  where: "Remote" | "Local";
  heading: string;
  list(): Promise<OwnedProcess[]>;
  stop(pid: number): Promise<unknown>;
  restart(pid: number): Promise<unknown>;
};

/** The processes the remote service of an attached server owns. */
export function Processes({ ui, profile, connectionId }: Props) {
  const source = useMemo<ProcessSource>(() => {
    const act =
      (method: "servers.processStop" | "servers.processRestart") =>
      (pid: number) =>
        ui.guard(profile.id, () => ui.host.call(method, { connectionId, pid }));
    return {
      id: profile.id,
      where: "Remote",
      heading: "Processes owned by the remote service",
      list: () => ui.host.call("servers.processes", { connectionId }),
      stop: act("servers.processStop"),
      restart: act("servers.processRestart"),
    };
  }, [ui, profile.id, connectionId]);
  return <ProcessList source={source} />;
}

/** The backend this window is connected to, and the processes it owns. */
export function LocalHost({ ui }: Pick<Props, "ui">) {
  const source = useMemo<ProcessSource>(
    () => ({
      id: LOCAL_HOST,
      where: "Local",
      heading: "Processes owned by this computer’s backend",
      list: () => ui.host.call("host.processes", {}),
      stop: (pid) => ui.host.call("host.processStop", { pid }),
      restart: (pid) => ui.host.call("host.processRestart", { pid }),
    }),
    [ui],
  );
  return (
    <div className={styles.view} aria-label="This Computer">
      <header>
        <div>
          <h1>This Computer</h1>
          <p>The backend this window runs on, without a remote server.</p>
        </div>
      </header>
      <ProcessList source={source} />
    </div>
  );
}

function ProcessList({ source }: { source: ProcessSource }) {
  const [processes, setProcesses] = useState<OwnedProcess[]>();
  const [problem, setProblem] = useState<SshDiagnostic | string>();
  const load = useCallback(async () => {
    try {
      setProcesses(await source.list());
      setProblem(undefined);
    } catch (error) {
      setProcesses(undefined);
      setProblem(
        asDiagnostic(error) ??
          (error instanceof Error ? error.message : String(error)),
      );
    }
  }, [source]);
  const refresh = useAction(
    `remote.processes:${source.id}`,
    `Refresh ${source.where} Processes`,
    "Remote",
    load,
  );
  useEffect(() => {
    void load();
    const timer = window.setInterval(() => void load(), 10_000);
    return () => window.clearInterval(timer);
  }, [load]);
  return (
    <section aria-label={`${source.where} processes`}>
      <header>
        <h2>{source.heading}</h2>
        <Button onClick={refresh}>Refresh</Button>
      </header>
      {problem &&
        (typeof problem === "string" ? (
          <p role="alert">{problem}</p>
        ) : (
          <p>
            {unavailable}. <Problem value={problem} />
          </p>
        ))}
      {processes &&
        (processes.length ? (
          <table>
            <thead>
              <tr>
                <th>PID</th>
                <th>Kind</th>
                <th>Belongs to</th>
                <th>Program</th>
                <th>Started</th>
                <th>Memory (KiB)</th>
                <th>CPU time</th>
                <th>Actions</th>
              </tr>
            </thead>
            <tbody>
              {processes.slice(0, SHOWN).map((process) => (
                <Process
                  key={process.pid}
                  source={source}
                  process={process}
                  changed={load}
                />
              ))}
            </tbody>
          </table>
        ) : (
          <p>No agent turn, terminal, task or language server is running.</p>
        ))}
      {processes && processes.length > SHOWN && (
        <p>
          Showing {SHOWN} of {processes.length} processes.
        </p>
      )}
    </section>
  );
}

function Process({
  source,
  process,
  changed,
}: {
  source: ProcessSource;
  process: OwnedProcess;
  changed(): Promise<void>;
}) {
  const { pid } = process;
  const stop = useAction(
    `remote.process.stop:${source.id}:${pid}`,
    `Stop ${source.where} Process`,
    "Remote",
    async () => {
      await source.stop(pid);
      await changed();
    },
  );
  const restart = useAction(
    `remote.process.restart:${source.id}:${pid}`,
    `Restart ${source.where} Agent Turn`,
    "Remote",
    async () => {
      await source.restart(pid);
      await changed();
    },
    process.kind !== "agent",
  );
  return (
    <tr>
      <td>{pid}</td>
      <td>{processKinds[process.kind]}</td>
      <td>{process.owner}</td>
      <td>{process.label}</td>
      <td>
        {process.startedAt
          ? new Date(process.startedAt).toLocaleString()
          : unavailable}
      </td>
      <td>{process.rssKib?.toLocaleString() ?? unavailable}</td>
      <td>
        {process.cpuMs === null
          ? unavailable
          : `${(process.cpuMs / 1000).toFixed(1)} s`}
      </td>
      <td>
        <Button size="sm" onClick={stop}>
          Stop
        </Button>{" "}
        {process.kind === "agent" && (
          <Button size="sm" onClick={restart}>
            Restart
          </Button>
        )}
      </td>
    </tr>
  );
}

export function Projects({
  ui,
  profile,
  connectionId,
  canOpen,
  open,
}: Props & { canOpen: boolean; open(directory: string): Promise<void> }) {
  const [projects, setProjects] = useState<ServerProject[]>([]);
  const [directory, setDirectory] = useState("");
  useEffect(() => {
    let mounted = true;
    void ui.host
      .call("servers.projects", { serverId: profile.id })
      .then((list) => {
        if (mounted) setProjects(list);
      })
      .catch(showError);
    return () => {
      mounted = false;
    };
  }, [ui, profile.id]);
  const add = useAction(
    `remote.project.add:${profile.id}`,
    "Add Project Directory",
    "Remote",
    async () => {
      setProjects(
        await ui.guard(profile.id, () =>
          ui.host.call("servers.projectAdd", { connectionId, directory }),
        ),
      );
      setDirectory("");
    },
    !directory.trim(),
  );
  return (
    <section aria-label="Project directories">
      <h2>Project directories</h2>
      <form
        className={styles.inline}
        onSubmit={(event) => {
          event.preventDefault();
          add();
        }}
      >
        <TextInput
          aria-label="Project directory"
          placeholder="Directory on the server"
          value={directory}
          onChange={(event) => setDirectory(event.target.value)}
        />
        <Button type="submit" disabled={!directory.trim()}>
          Add Project Directory
        </Button>
      </form>
      {projects.length ? (
        <table>
          <thead>
            <tr>
              <th>Directory</th>
              <th>Last opened or added</th>
              <th>Actions</th>
            </tr>
          </thead>
          <tbody>
            {projects.map((project) => (
              <Project
                key={project.path}
                ui={ui}
                profile={profile}
                project={project}
                canOpen={canOpen}
                open={open}
                changed={setProjects}
              />
            ))}
          </tbody>
        </table>
      ) : (
        <p>
          No project directory yet. Add one here, or open a remote workspace.
        </p>
      )}
    </section>
  );
}

function Project({
  ui,
  profile,
  project,
  canOpen,
  open,
  changed,
}: Pick<Props, "ui" | "profile"> & {
  project: ServerProject;
  canOpen: boolean;
  open(directory: string): Promise<void>;
  changed(projects: ServerProject[]): void;
}) {
  const { path } = project;
  const openProject = useAction(
    `remote.project.open:${profile.id}:${path}`,
    "Open Project Directory",
    "Remote",
    () => open(path),
    !canOpen,
  );
  const remove = useAction(
    `remote.project.remove:${profile.id}:${path}`,
    "Remove Project Directory from List",
    "Remote",
    async () =>
      changed(
        await ui.host.call("servers.projectRemove", {
          serverId: profile.id,
          path,
        }),
      ),
  );
  return (
    <tr>
      <td>{path}</td>
      <td>{new Date(project.lastOpenedAt).toLocaleString()}</td>
      <td>
        <Button size="sm" onClick={openProject} disabled={!canOpen}>
          Open
        </Button>{" "}
        <Button size="sm" onClick={remove}>
          Remove from List
        </Button>
      </td>
    </tr>
  );
}

export function ServiceLog({ ui, profile, connectionId }: Props) {
  const [log, setLog] = useState<DaemonLog>();
  const refresh = useAction(
    `remote.serviceLog:${profile.id}`,
    "Refresh Remote Service Log",
    "Remote",
    async () =>
      setLog(
        await ui.guard(profile.id, () =>
          ui.host.call("servers.daemonLog", { connectionId }),
        ),
      ),
  );
  return (
    <details
      onToggle={(event) => {
        if (event.currentTarget.open) refresh();
      }}
    >
      <summary>Remote service log</summary>
      <Button onClick={refresh}>Refresh service log</Button>
      {log &&
        (log.text ? (
          <>
            <p>End of {log.path}</p>
            <pre aria-label="Remote service log">{log.text}</pre>
          </>
        ) : (
          <p>
            No log at {log.path}. The remote service writes one in persistent
            mode, once it has been started.
          </p>
        ))}
    </details>
  );
}
