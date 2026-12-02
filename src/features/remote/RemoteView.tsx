import { Select } from "../../design/primitives/settingsControls";
import { useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { Button, TextInput } from "../../design/primitives/controls";
import { Switch } from "../../design/primitives/settingsControls";
import { confirm, ModalFrame } from "../../design/primitives/Dialog";
import { showError, showToast } from "../../shell/toasts";
import { useAction } from "../../shell/useAction";
import type { DaemonStatus } from "../../protocol/generated/DaemonStatus";
import type { HelperInstalled } from "../../protocol/generated/HelperInstalled";
import type { HelperMode } from "../../protocol/generated/HelperMode";
import type { HelperStatus } from "../../protocol/generated/HelperStatus";
import type { ServerFacts } from "../../protocol/generated/ServerFacts";
import type { ServerLatency } from "../../protocol/generated/ServerLatency";
import type { ServerOptions } from "../../protocol/generated/ServerOptions";
import type { ServerProfile } from "../../protocol/generated/ServerProfile";
import type { SshAuth } from "../../protocol/generated/SshAuth";
import type { TunnelStatus } from "../../protocol/generated/TunnelStatus";
import { address, asDiagnostic, LOCAL_HOST, remoteStore } from "./RemoteUI";
import type { RemoteNavigation, RemoteUI } from "./RemoteUI";
import { ManualSetup } from "./ManualSetup";
import {
  duration,
  LocalHost,
  Processes,
  Projects,
  ServiceLog,
  Tools,
} from "./ServerDetails";
import styles from "./remote.module.css";

const initial: ServerOptions = {
  name: "",
  host: "",
  port: 22,
  username: "",
  authMethod: "agent",
  keyPath: null,
  jumpServerId: null,
  defaultDir: null,
  connectTimeoutSecs: 15,
  keepaliveSecs: 30,
  autoReconnect: true,
  helperMode: "persistent",
};
const helperModes = {
  persistent:
    "Persistent: the remote service keeps running on the server after you disconnect, so agent turns and terminals continue until you stop it.",
  session:
    "Session: the remote service runs only while this app is connected and stops, with its running work, when the SSH connection closes.",
};
export function RemoteSidebar({
  ui,
  open,
}: {
  ui: RemoteUI;
  open(id: string): void;
}) {
  const { profiles, states, latency } = remoteStore();
  const [editing, setEditing] = useState(false);
  const add = useAction("remote.add", "Add Server", "Remote", () =>
    setEditing(true),
  );
  const local = useAction(
    "remote.show:local",
    "Show This Computer’s Processes",
    "Remote",
    () => open(LOCAL_HOST),
  );
  return (
    <section className={styles.sidebar} aria-label="Remote Servers">
      <header>
        <h2>Remote Servers</h2>
        <Button size="sm" onClick={add}>
          Add
        </Button>
      </header>
      <button type="button" className={styles.profile} onClick={local}>
        <span className={styles.dot} data-state="connected" aria-hidden />
        <span>
          <strong>This Computer</strong>
          <small>Local backend</small>
        </span>
      </button>
      {profiles.map((profile) => (
        <ProfileRow
          key={profile.id}
          profile={profile}
          state={states[profile.id]?.state}
          sshMs={
            // Only a measurement of the connection that is up now.
            states[profile.id]?.state === "connected" &&
            latency[profile.id]?.connectionId ===
              states[profile.id]?.connectionId
              ? latency[profile.id]?.sshMs
              : undefined
          }
          open={open}
        />
      ))}
      {editing && (
        <ServerForm
          ui={ui}
          cancel={() => setEditing(false)}
          saved={(id) => {
            setEditing(false);
            open(id);
          }}
        />
      )}
    </section>
  );
}

function ProfileRow({
  profile,
  state,
  sshMs,
  open,
}: {
  profile: ServerProfile;
  state?: string;
  /** The measured SSH round trip, when there is one. */
  sshMs?: number | null;
  open(id: string): void;
}) {
  const select = useAction(
    `remote.show:${profile.id}`,
    profile.options.name,
    "Remote",
    () => open(profile.id),
  );
  return (
    <button type="button" className={styles.profile} onClick={select}>
      <span
        className={styles.dot}
        data-state={state ?? "disconnected"}
        aria-label={state ?? "disconnected"}
      />
      <span>
        <strong>{profile.options.name}</strong>
        <small>
          {address(profile.options)}
          {typeof sshMs === "number" && ` · ${sshMs} ms`}
        </small>
      </span>
    </button>
  );
}

export function RemoteSecretPrompt() {
  const prompt = remoteStore((state) => state.prompt);
  return prompt ? (
    <SecretForm
      key={prompt.label}
      label={prompt.label}
      submit={prompt.submit}
    />
  ) : null;
}
function SecretForm({
  label,
  submit,
}: {
  label: string;
  submit(value?: string): void;
}) {
  const [value, setValue] = useState("");
  return (
    <ModalFrame label={label} cancel={() => submit()}>
      <form
        className={styles.form}
        onSubmit={(event) => {
          event.preventDefault();
          submit(value);
          setValue("");
        }}
      >
        <h2>{label}</h2>
        <TextInput
          type="password"
          aria-label={label}
          value={value}
          autoComplete="off"
          onChange={(event) => setValue(event.target.value)}
        />
        <div className={styles.actions}>
          <Button onClick={() => submit()}>Cancel</Button>
          <Button variant="primary" type="submit">
            Continue
          </Button>
        </div>
      </form>
    </ModalFrame>
  );
}

function ServerForm({
  ui,
  profile,
  cancel,
  saved,
}: {
  ui: RemoteUI;
  profile?: ServerProfile;
  cancel(): void;
  saved(id: string): void;
}) {
  const [value, setValue] = useState(profile?.options ?? initial);
  const [error, setError] = useState("");
  const [busy, setBusy] = useState(false);
  const profiles = remoteStore((state) => state.profiles);
  function change<K extends keyof ServerOptions>(
    key: K,
    update: ServerOptions[K],
  ) {
    setValue((prior) => ({ ...prior, [key]: update }));
  }
  function field(
    label: string,
    key: "name" | "host" | "username" | "keyPath" | "defaultDir",
    required = false,
  ) {
    return (
      <label>
        {label}
        <TextInput
          value={value[key] ?? ""}
          required={required}
          onChange={(event) => change(key, event.target.value)}
        />
      </label>
    );
  }
  function number(
    label: string,
    key: "port" | "connectTimeoutSecs" | "keepaliveSecs",
    min: number,
    max: number,
  ) {
    return (
      <label>
        {label}
        <TextInput
          type="number"
          min={min}
          max={max}
          required
          value={value[key]}
          onChange={(event) => change(key, Number(event.target.value))}
        />
      </label>
    );
  }
  const save = useAction(
    "remote.saveProfile",
    "Save Server",
    "Remote",
    async () => {
      if (busy) return;
      setBusy(true);
      setError("");
      try {
        saved(
          (
            await ui.save(
              {
                ...value,
                keyPath:
                  value.authMethod === "key" ? value.keyPath || null : null,
                defaultDir: value.defaultDir || null,
              },
              profile?.id,
            )
          ).id,
        );
      } catch (error) {
        setError(error instanceof Error ? error.message : String(error));
      } finally {
        setBusy(false);
      }
    },
  );
  const title = profile ? "Edit Server" : "Add Server";
  return (
    <ModalFrame label={title} cancel={cancel}>
      <form
        className={styles.form}
        onSubmit={(event) => {
          event.preventDefault();
          save();
        }}
      >
        <h2>{title}</h2>
        <div className={styles.fields}>
          {field("Name", "name", true)}
          {field("Host", "host", true)}
          {number("Port", "port", 1, 65535)}
          {field("Username", "username", true)}
          <div className={styles.field}>
            <span>Authentication</span>
            <Select
              label="Authentication"
              value={value.authMethod}
              options={["agent", "key", "password"]}
              format={(method) =>
                ({
                  agent: "SSH agent",
                  key: "Private key",
                  password: "Password",
                })[method] ?? method
              }
              onChange={(method) => change("authMethod", method as SshAuth)}
            />
          </div>
          <div className={styles.field}>
            <span>Jump server</span>
            <Select
              label="Jump server"
              value={value.jumpServerId ?? ""}
              options={[
                "",
                ...profiles
                  .filter(
                    ({ id, options }) =>
                      id !== profile?.id && !options.jumpServerId,
                  )
                  .map(({ id }) => id),
              ]}
              format={(id) =>
                id
                  ? (profiles.find((item) => item.id === id)?.options.name ??
                    id)
                  : "None"
              }
              onChange={(id) => change("jumpServerId", id || null)}
            />
          </div>
          {value.authMethod === "key" && (
            <div>
              {field("Private key file", "keyPath", true)}
              <small>
                The key is read by the app at connect time and never copied.
              </small>
            </div>
          )}
          {value.authMethod === "password" && (
            <small>Asked each time, never stored.</small>
          )}
          {field("Default directory", "defaultDir")}
          {number("Connect timeout (seconds)", "connectTimeoutSecs", 1, 300)}
          {number("Keepalive (seconds)", "keepaliveSecs", 0, 3600)}
          <label className={styles.inline}>
            Auto-reconnect{" "}
            <Switch
              label="Auto-reconnect"
              checked={value.autoReconnect}
              onChange={(next) => change("autoReconnect", next)}
            />
          </label>
          <div className={styles.field}>
            <span>Remote service</span>
            <Select
              label="Remote service"
              value={value.helperMode ?? "session"}
              options={["persistent", "session"]}
              format={(mode) =>
                mode === "persistent" ? "Persistent" : "Session"
              }
              onChange={(mode) => change("helperMode", mode as HelperMode)}
            />
            <small>{helperModes[value.helperMode ?? "session"]}</small>
          </div>
        </div>
        {error && <p role="alert">{error}</p>}
        <div className={styles.actions}>
          <Button onClick={cancel}>Cancel</Button>
          <Button variant="primary" type="submit" disabled={busy}>
            Save Server
          </Button>
        </div>
      </form>
    </ModalFrame>
  );
}

type ServerViewProps = {
  /** A server profile, or `LOCAL_HOST` for this window's own backend. */
  id: string;
  navigation: RemoteNavigation;
  attach: (
    profile: ServerProfile,
    connectionId: string,
    directory: string,
  ) => Promise<void>;
  close(): void;
};

export function ServerView(props: ServerViewProps) {
  return props.id === LOCAL_HOST ? (
    <LocalHost ui={props.navigation.local} />
  ) : (
    <ProfileView {...props} />
  );
}

function ProfileView({ id, navigation, attach, close }: ServerViewProps) {
  const ui = navigation.local;
  const { profiles, states, facts, latency, diagnostics } = remoteStore();
  const profile = profiles.find((profile) => profile.id === id);
  const state = states[id];
  const [editing, setEditing] = useState(false);
  const [log, setLog] = useState<Awaited<ReturnType<typeof getLog>>>([]);
  const [busy, setBusy] = useState(false);
  const diagnostic = diagnostics[id] ?? state?.diagnostic;
  // A failure further down the view is explained here: bring it into sight.
  const explained = useRef<HTMLElement>(null);
  useEffect(() => {
    if (diagnostic) explained.current?.scrollIntoView?.({ block: "nearest" });
  }, [diagnostic]);
  const getLog = () => ui.host.call("servers.log", { serverId: id });
  const refreshLog = useAction(
    `remote.log:${id}`,
    "Refresh Connection Log",
    "Remote",
    async () => setLog(await getLog()),
  );
  const edit = useAction(`remote.edit:${id}`, "Edit Server", "Remote", () =>
    setEditing(true),
  );
  const connect = useAction(
    `remote.connect:${id}`,
    "Connect",
    "Remote",
    async () => {
      if (!profile) return;
      setBusy(true);
      try {
        await ui.connect(profile);
      } finally {
        setBusy(false);
      }
    },
    busy,
  );
  const disconnect = useAction(
    `remote.disconnect:${id}`,
    "Disconnect",
    "Remote",
    async () => {
      if (state) await ui.disconnect(state.connectionId);
    },
  );
  const refresh = useAction(
    `remote.probe:${id}`,
    "Refresh Server Facts",
    "Remote",
    async () => {
      if (state && profile)
        await ui.guard(id, () => ui.probe(profile, state.connectionId));
    },
  );
  const forget = useAction(
    `remote.forget:${id}`,
    "Forget Stored Key",
    "Remote",
    async () => {
      if (profile && diagnostic) await ui.forget(profile, diagnostic);
    },
  );
  const remove = useAction(
    `remote.remove:${id}`,
    "Delete Server",
    "Remote",
    async () => {
      if (
        !profile ||
        (await confirm({
          title: "Delete server profile?",
          body: profile.options.name,
          cancelId: "cancel",
          actions: [
            { id: "delete", label: "Delete Profile" },
            { id: "cancel", label: "Cancel" },
          ],
        })) !== "delete"
      )
        return;
      await ui.host.call("servers.delete", { serverId: id });
      await ui.refresh();
      close();
    },
  );
  if (!profile)
    return <main className={styles.view}>Server profile unavailable</main>;
  return (
    <div className={styles.view} aria-label={profile.options.name}>
      <header>
        <div>
          <h1>{profile.options.name}</h1>
          <p>{address(profile.options)}</p>
        </div>
        <span className={styles.state} data-state={state?.state}>
          {state?.state ?? "disconnected"}
        </span>
        {state && state.state !== "disconnected" ? (
          <Button onClick={disconnect}>Disconnect</Button>
        ) : (
          <Button variant="primary" onClick={connect} disabled={busy}>
            Connect
          </Button>
        )}
        <Button onClick={edit}>Edit</Button>
        <Button onClick={remove}>Delete</Button>
      </header>
      {editing && (
        <ServerForm
          ui={ui}
          profile={profile}
          cancel={() => setEditing(false)}
          saved={() => setEditing(false)}
        />
      )}
      {diagnostic && (
        <section className={styles.diagnostic} role="alert" ref={explained}>
          <h2>{diagnostic.summary}</h2>
          {diagnostic.kind === "host_key_mismatch" ? (
            <>
              <p>
                A changed host key can mean the server was reinstalled or that
                someone is intercepting the connection.
              </p>
              <dl>
                <dt>Presented fingerprint</dt>
                <dd>{diagnostic.fingerprintPresented}</dd>
                <dt>Known fingerprints</dt>
                <dd>{diagnostic.fingerprintsKnown?.join(", ")}</dd>
                <dt>Source</dt>
                <dd>
                  {diagnostic.sourceFile}:{diagnostic.line}
                </dd>
              </dl>
              {diagnostic.managed && (
                <Button onClick={forget}>Forget Stored Key…</Button>
              )}
            </>
          ) : (
            <p>{diagnostic.detail}</p>
          )}
          <p>{diagnostic.suggestion}</p>
        </section>
      )}
      {state?.state === "connected" && (
        <Connected
          key={state.connectionId}
          ui={ui}
          profile={profile}
          connectionId={state.connectionId}
          facts={facts[id]}
          latency={latency[id]}
          refresh={refresh}
          attach={attach}
          release={
            navigation.background?.target.profile.id === id
              ? navigation.returnLocal
              : undefined
          }
        />
      )}
      <details
        onToggle={(event) => {
          if (event.currentTarget.open) refreshLog();
        }}
      >
        <summary>Connection log</summary>
        <Button onClick={refreshLog}>Refresh log</Button>
        <ol>
          {log.map(({ ts, level, message }, index) => (
            <li key={`${ts}:${index}`}>
              {ts} · {level} · {message}
            </li>
          ))}
        </ol>
      </details>
      {state?.state === "connected" && (
        <ServiceLog
          // Not the key of Connected above: siblings with one key are remounted on every
          // render, and each mount reads from the server.
          key={`log:${state.connectionId}`}
          ui={ui}
          profile={profile}
          connectionId={state.connectionId}
        />
      )}
    </div>
  );
}

/**
 * What an install reported about how the remote service will be started from now on; empty
 * in session mode. It says nothing about a service that is already running: that is the
 * "Supervised by" line, read from the server.
 */
function supervision({ service, serviceNote }: HelperInstalled) {
  if (service === "detached")
    return `The remote service is not supervised by systemd: when this app starts it, it runs as a detached process. A unit that is already enabled on the server is still started by systemd at the account's next login. ${serviceNote ?? "The reason is unavailable."}`;
  if (service === "systemd")
    return serviceNote
      ? `The systemd user unit viscosityd.service that was already installed on the server still starts the remote service; this install put it back as it was. ${serviceNote}`
      : "The systemd user unit viscosityd.service is installed and enabled: it starts the remote service the next time it is started and at boot, and restarts it after a failure.";
  return "";
}

function Connected({
  ui,
  profile,
  connectionId,
  facts,
  latency,
  refresh,
  attach,
  release,
}: {
  ui: RemoteUI;
  profile: ServerProfile;
  connectionId: string;
  facts?: ServerFacts;
  latency?: ServerLatency;
  refresh(): void;
  /** Closes this server's remote workspace when one is open in the background. */
  release?(): Promise<void>;
  attach: (
    profile: ServerProfile,
    connectionId: string,
    directory: string,
  ) => Promise<void>;
}) {
  const [status, setStatus] = useState<HelperStatus>();
  const [helperError, setHelperError] = useState("");
  // What the last install on this connection reported about supervision.
  const [supervised, setSupervised] = useState("");
  const [directory, setDirectory] = useState(profile.options.defaultDir ?? "");
  const persistent = profile.options.helperMode === "persistent";
  // undefined: not read yet; null: the server did not give an answer.
  const [daemon, setDaemon] = useState<DaemonStatus | null>();
  const get = () => ui.host.call("servers.helperStatus", { connectionId });
  useEffect(() => {
    let mounted = true;
    const failed = (err: unknown) => {
      if (!mounted) return;
      const diagnostic = asDiagnostic(err);
      // A specific cause is shown in full above. It is also named here, where it stays
      // when a later action replaces what is shown above.
      if (diagnostic) ui.diagnose(profile.id, diagnostic);
      setHelperError(err instanceof Error ? err.message : String(err));
    };
    void ui.host
      .call("servers.helperStatus", { connectionId })
      .then((status) => {
        if (mounted) setStatus(status);
      })
      .catch(failed);
    // Whatever the profile says now: an earlier connection may have left a service running.
    void ui.host
      .call("servers.daemonStatus", { connectionId })
      .then((status) => {
        if (mounted) setDaemon(status);
      })
      .catch((err: unknown) => {
        if (mounted) setDaemon(null);
        failed(err);
      });
    return () => {
      mounted = false;
    };
  }, [ui, connectionId, persistent, profile.id]);
  // Latency and resource usage are kept current while this view is open. A run of
  // failures is shown once, with its cause above when it has one.
  useEffect(() => {
    let open = true;
    let failing = false;
    const failed = (error: unknown) => {
      // The connection ended and this view with it: the state change already says so.
      if (!open || failing) return;
      failing = true;
      const diagnostic = asDiagnostic(error);
      if (diagnostic) ui.diagnose(profile.id, diagnostic);
      showError(error);
    };
    const read = () =>
      void ui.probe(profile, connectionId).then(() => {
        failing = false;
      }, failed);
    const timer = window.setInterval(read, 15_000);
    read();
    return () => {
      open = false;
      window.clearInterval(timer);
    };
  }, [ui, profile, connectionId]);
  const stopDaemon = useAction(
    `remote.stopDaemon:${profile.id}`,
    "Stop Remote Service",
    "Remote",
    async () => {
      if (
        (await confirm({
          title: "Stop the remote service?",
          body: `Agent turns and terminals running on ${profile.options.name} end now, and those turns are shown as interrupted. Sessions and files stay on the server. The service starts again the next time a remote workspace is opened.${release ? " The remote workspace open in the background is closed first." : ""}`,
          cancelId: "cancel",
          actions: [
            { id: "stop", label: "Stop Remote Service", variant: "primary" },
            { id: "cancel", label: "Cancel" },
          ],
        })) !== "stop"
      )
        return;
      // Otherwise the open workspace would re-attach and start the service again.
      await release?.();
      const stopped = await ui.guard(profile.id, () =>
        ui.host.call("servers.daemonStop", { connectionId, confirm: true }),
      );
      setDaemon(stopped);
      setStatus(await get());
      showToast(
        stopped.forced
          ? "The remote service did not exit when asked and was killed. Agent processes it started may still be running on the server."
          : "Remote service stopped.",
      );
    },
    !daemon?.running,
  );
  const openTerminal = useAction(
    `remote.terminal:${profile.id}`,
    "Open Remote Terminal",
    "Remote",
    () =>
      ui.guard(profile.id, () =>
        ui.terminals.open(
          connectionId,
          `${profile.options.name}: shell`,
          profile.options.defaultDir ?? undefined,
        ),
      ),
  );
  const install = useAction(
    `remote.install:${profile.id}`,
    "Install Helper",
    "Remote",
    async () => {
      if (
        (await confirm({
          title: "Install Helper?",
          body: `Upload ${status?.binaryName ?? "viscosityd"} (${status?.binarySize?.toLocaleString() ?? "unavailable"} bytes) to ${status?.path}. The helper listens only on the server’s loopback interface and ${profile.options.helperMode === "persistent" ? "keeps running after the SSH connection closes, until it is stopped or uninstalled" : "stops when the SSH connection closes"}.`,
          cancelId: "cancel",
          actions: [
            { id: "install", label: "Install Helper", variant: "primary" },
            { id: "cancel", label: "Cancel" },
          ],
        })) !== "install"
      )
        return;
      const result = await ui.guard(profile.id, () =>
        ui.host.call("servers.helperInstall", { connectionId }),
      );
      setStatus(result.status);
      const service = supervision(result);
      setSupervised(service);
      showToast(
        `${
          result.hashVerified
            ? "Helper installed. SHA-256 and size verified."
            : "Helper installed. Size verified. SHA-256 unavailable."
        } ${service}`.trim(),
      );
    },
    !status?.binarySize,
  );
  const uninstall = useAction(
    `remote.uninstall:${profile.id}`,
    "Uninstall Helper",
    "Remote",
    async () => {
      if (
        (await confirm({
          title: "Uninstall Helper?",
          body: "Stop the helper and remove ~/.viscosity-code/bin and ~/.viscosity-code/daemon, including remote helper settings and recovery data, and the systemd user unit viscosityd.service when one is installed.",
          cancelId: "cancel",
          actions: [
            { id: "remove", label: "Uninstall Helper", variant: "primary" },
            { id: "cancel", label: "Cancel" },
          ],
        })) !== "remove"
      )
        return;
      await release?.();
      const { removed } = await ui.guard(profile.id, () =>
        ui.host.call("servers.helperUninstall", {
          connectionId,
          confirm: true,
        }),
      );
      // The unit an install reported went with the rest.
      setSupervised("");
      setStatus(await get());
      setDaemon(await ui.host.call("servers.daemonStatus", { connectionId }));
      showToast(
        removed.length
          ? `Removed ${removed.join(", ")}`
          : "No helper files were present.",
      );
    },
    !status?.installed,
  );
  const [manual, setManual] = useState(false);
  const showManual = useAction(
    `remote.manualSetup:${profile.id}`,
    "Show Manual Server Setup",
    "Remote",
    () => setManual(true),
  );
  const open = useAction(
    `remote.attach:${profile.id}`,
    "Open Remote Workspace",
    "Remote",
    () => ui.guard(profile.id, () => attach(profile, connectionId, directory)),
    !status?.installed,
  );
  return (
    <>
      <section aria-label="Server overview">
        <header>
          <h2>Overview</h2>
          <Button onClick={refresh}>Refresh</Button>
        </header>
        {facts ? (
          <>
            <p>Read {new Date(facts.readAt).toLocaleString()}</p>
            <Facts facts={facts} latency={latency} />
          </>
        ) : (
          <p>Unavailable</p>
        )}
      </section>
      <section>
        <h2>Terminal</h2>
        <Button onClick={openTerminal}>Open Remote Terminal</Button>
      </section>
      <Tools ui={ui} profile={profile} connectionId={connectionId} />
      <Forwarding connectionId={connectionId} serverId={profile.id} ui={ui} />
      <Projects
        ui={ui}
        profile={profile}
        connectionId={connectionId}
        canOpen={!!status?.installed}
        open={(path) =>
          ui.guard(profile.id, () => attach(profile, connectionId, path))
        }
      />
      <Processes ui={ui} profile={profile} connectionId={connectionId} />
      <section>
        <h2>Remote workspace</h2>
        {helperError && <p role="alert">{helperError}</p>}
        <p>
          {status
            ? status.installed
              ? `Installed · ${status.installedVersion ?? "version unavailable"} · ${status.running ? "Attached" : "Not attached"}`
              : "Helper not installed"
            : "Helper status unavailable"}
        </p>
        {!daemon?.running ? (
          // Session mode has no service of its own to report between connections.
          (persistent || daemon === null) && (
            <p>
              {daemon
                ? "Remote service not running"
                : "Remote service state unavailable"}
            </p>
          )
        ) : (
          <dl className={styles.facts} aria-label="Remote service">
            {[
              ["Remote service", "Running"],
              ["Process ID", daemon.pid],
              ["Instance", daemon.instanceId],
              ["Version", daemon.hostVersion],
              [
                "Supervised by",
                daemon.managedBy &&
                  {
                    systemd: "systemd user unit viscosityd.service",
                    detached: "Nothing (detached process)",
                  }[daemon.managedBy],
              ],
            ].map(([label, value]) => (
              <div key={label}>
                <dt>{label}</dt>
                <dd>{value ?? "Unavailable"}</dd>
              </div>
            ))}
          </dl>
        )}
        {daemon?.running && !persistent && (
          <p role="alert">
            A persistent remote service from an earlier connection is still
            running on this server. This profile now uses session mode, which
            cannot start while it runs: stop the remote service, or switch the
            profile back to persistent.
          </p>
        )}
        {daemon?.running && daemon.serviceNote && (
          <p role="alert">
            This remote service, its agent turns and its terminals will not keep
            running after you disconnect. {daemon.serviceNote}
          </p>
        )}
        {supervised && <p>{supervised}</p>}
        <small>{helperModes[persistent ? "persistent" : "session"]}</small>
        {status && !status.binarySize && (
          // The reason the button below is disabled, and what to do instead.
          <p role="note">
            This build of Viscosity Code bundles no helper for this server (
            {[facts?.os, facts?.arch].filter(Boolean).join(" ") ||
              "platform unavailable"}
            ), so it cannot install one. Install viscosityd on the server by
            hand: Show Manual Server Setup opens the instructions and the files
            they use. Open Remote Workspace works from here once {status.path}{" "}
            exists on the server.
          </p>
        )}
        {manual && <ManualSetup close={() => setManual(false)} />}
        <div className={styles.inline}>
          <Button onClick={install} disabled={!status?.binarySize}>
            Install Helper…
          </Button>
          <Button onClick={uninstall} disabled={!status?.installed}>
            Uninstall Helper…
          </Button>
          <Button onClick={showManual}>Show Manual Server Setup</Button>
          {(persistent || daemon?.running) && (
            <Button onClick={stopDaemon} disabled={!daemon?.running}>
              Stop Remote Service…
            </Button>
          )}
        </div>
        <div className={styles.inline}>
          <TextInput
            aria-label="Remote directory"
            value={directory}
            placeholder="Remote home directory"
            onChange={(event) => setDirectory(event.target.value)}
          />
          <Button
            variant="primary"
            onClick={open}
            disabled={!status?.installed}
          >
            Open Remote Workspace
          </Button>
        </div>
      </section>
    </>
  );
}

function Facts({
  facts,
  latency,
}: {
  facts: ServerFacts;
  latency?: ServerLatency;
}) {
  const ms = (value: number | null | undefined) =>
    value === null || value === undefined ? null : `${value} ms`;
  const values = [
    ["SSH round trip", ms(latency ? latency.sshMs : facts.latencyMs)],
    ["Remote service round trip (host.hello)", ms(latency?.helloMs)],
    ["Uptime", facts.uptimeSecs === null ? null : duration(facts.uptimeSecs)],
    ["OS", facts.os],
    ["Architecture", facts.arch],
    ["Distribution", facts.distribution],
    ["Hostname", facts.hostname],
    ["CPU count", facts.cpuCount],
    ["Load", facts.load],
    ["Memory total (KiB)", facts.memoryTotalKib],
    ["Memory available (KiB)", facts.memoryAvailableKib],
    ["Project directory disk total (KiB)", facts.diskTotalKib],
    ["Project directory disk available (KiB)", facts.diskAvailableKib],
    ["Data directory disk total (KiB)", facts.dataDiskTotalKib],
    ["Data directory disk available (KiB)", facts.dataDiskAvailableKib],
  ];
  return (
    <dl className={styles.facts}>
      {values.map(([label, value]) => (
        <div key={label}>
          <dt>{label}</dt>
          <dd>{value ?? "Unavailable"}</dd>
        </div>
      ))}
    </dl>
  );
}

function Forwarding({
  ui,
  connectionId,
  serverId,
}: {
  ui: RemoteUI;
  connectionId: string;
  serverId: string;
}) {
  const tunnels = remoteStore((state) => state.tunnels);
  const [remoteHost, setRemoteHost] = useState("127.0.0.1");
  const [remotePort, setRemotePort] = useState("");
  const [localPort, setLocalPort] = useState("0");
  const [label, setLabel] = useState("");
  const add = useAction(
    `remote.forward:${connectionId}`,
    "Add Forward",
    "Remote",
    async () => {
      await ui.guard(serverId, () =>
        ui.host.call("tunnels.add", {
          connectionId,
          remoteHost,
          remotePort: Number(remotePort),
          localPort: Number(localPort),
          label: label.trim() || undefined,
        }),
      );
    },
  );
  return (
    <section>
      <h2>Port forwarding</h2>
      <form
        className={styles.inline}
        onSubmit={(event) => {
          event.preventDefault();
          add();
        }}
      >
        <TextInput
          aria-label="Label"
          placeholder="Label"
          value={label}
          onChange={(event) => setLabel(event.target.value)}
        />
        <TextInput
          aria-label="Local port"
          type="number"
          min={0}
          max={65535}
          value={localPort}
          onChange={(event) => setLocalPort(event.target.value)}
        />
        <TextInput
          aria-label="Remote host"
          value={remoteHost}
          required
          onChange={(event) => setRemoteHost(event.target.value)}
        />
        <TextInput
          aria-label="Remote port"
          placeholder="Remote port"
          type="number"
          min={1}
          max={65535}
          required
          value={remotePort}
          onChange={(event) => setRemotePort(event.target.value)}
        />
        <Button type="submit">Add Forward</Button>
      </form>
      <table>
        <thead>
          <tr>
            <th>Label</th>
            <th>Local port</th>
            <th>Destination</th>
            <th>Status</th>
            <th>Connections</th>
            <th>Sent / received bytes</th>
            <th>Actions</th>
          </tr>
        </thead>
        <tbody>
          {tunnels
            .filter((value) => value.connectionId === connectionId)
            .map((tunnel) => (
              <Forward
                key={tunnel.tunnelId}
                tunnel={tunnel}
                serverId={serverId}
                ui={ui}
              />
            ))}
        </tbody>
      </table>
    </section>
  );
}

function Forward({
  ui,
  tunnel,
  serverId,
}: {
  ui: RemoteUI;
  tunnel: TunnelStatus;
  serverId: string;
}) {
  const check = useAction(
    `remote.check:${tunnel.tunnelId}`,
    "Check Forward",
    "Remote",
    async () => {
      await ui.guard(serverId, () =>
        ui.host.call("tunnels.check", { tunnelId: tunnel.tunnelId }),
      );
    },
  );
  const remove = useAction(
    `remote.removeForward:${tunnel.tunnelId}`,
    "Remove Forward",
    "Remote",
    async () => {
      await ui.host.call("tunnels.remove", { tunnelId: tunnel.tunnelId });
    },
  );
  const open = useAction(
    `remote.openForward:${tunnel.tunnelId}`,
    "Open Forward in Browser",
    "Remote",
    async () => {
      const url = `http://127.0.0.1:${tunnel.localPort}`;
      if (ui.host.kind === "tauri")
        await invoke("plugin:opener|open_url", { url });
      else window.open(url, "_blank", "noopener,noreferrer");
    },
    tunnel.state !== "active",
  );
  return (
    <tr>
      <td>{tunnel.label ?? "—"}</td>
      <td>{tunnel.localPort}</td>
      <td>
        {tunnel.remoteHost}:{tunnel.remotePort}
      </td>
      <td>
        {tunnel.state === "active"
          ? "Active"
          : tunnel.state === "port_in_use"
            ? "Port in use"
            : "Unreachable"}
        {tunnel.diagnostic ? (
          <small>
            {tunnel.diagnostic.summary}. {tunnel.diagnostic.detail}{" "}
            {tunnel.diagnostic.suggestion}
          </small>
        ) : (
          tunnel.reason && <small>{tunnel.reason}</small>
        )}
      </td>
      <td>{tunnel.connections}</td>
      <td>
        {tunnel.bytesSent} / {tunnel.bytesReceived}
      </td>
      <td>
        <Button size="sm" onClick={check}>
          Check
        </Button>{" "}
        <Button size="sm" onClick={remove}>
          Remove
        </Button>{" "}
        <Button size="sm" onClick={open} disabled={tunnel.state !== "active"}>
          Open
        </Button>
      </td>
    </tr>
  );
}
