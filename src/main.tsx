import { AppMark } from "./design/AppMark";
import { createRoot } from "react-dom/client";
import { flushSync } from "react-dom";
import type { ReactNode } from "react";
import "./design/base.css";
import { applyTheme, parseTheme } from "./design/theme";
import monoLight from "./design/themes/mono-light.json";
import monoDark from "./design/themes/mono-dark.json";
import { BackgroundLayer } from "./features/background/BackgroundLayer";
import { editorStore } from "./features/editor/documents";
import {
  asDiagnostic,
  RemoteUI,
  remoteStore,
} from "./features/remote/RemoteUI";
import type {
  RemoteNavigation,
  RemoteTarget,
} from "./features/remote/RemoteUI";
import { RemoteSecretPrompt } from "./features/remote/RemoteView";
import { connectAppearance } from "./features/settings/appearance";
import {
  connectSettings,
  loadWorkspaceSettings,
} from "./features/settings/settingsStore";
import { latestWorkspaceState } from "./features/workspace/workspaceState";
import { workspaceStore } from "./features/workspace/workspaceStore";
import { connect } from "./host/connect";
import { HostError } from "./host/connection";
import type { HostConnection } from "./host/connection";
import { describeRetry, restarted, retry } from "./host/reconnect";
import type { Retry, RetryStatus } from "./host/reconnect";
import { wsConnection } from "./host/wsConnection";
import type { WsConnection } from "./host/wsConnection";
import type { HelloResult } from "./protocol/generated/HelloResult";
import type { ServerAttached } from "./protocol/generated/ServerAttached";
import type { PutRecoveryParams } from "./protocol/generated/PutRecoveryParams";
import type { Workspace } from "./protocol/generated/Workspace";
import { PROTOCOL_VERSION } from "./protocol/methods";
import { AppShell, restoreWorkspace } from "./shell/AppShell";
import { showError, showToast, ToastList } from "./shell/toasts";
import { useAction } from "./shell/useAction";
import { Button } from "./design/primitives/controls";
import { ModalFrame } from "./design/primitives/Dialog";
import styles from "./shell/shell.module.css";
import type { ShareJoined } from "./protocol/generated/ShareJoined";
import type { GuestSession } from "./features/codeshare/controller";
import { guestConnection } from "./features/codeshare/guestConnection";
import { joinActions } from "./features/codeshare/JoinDialog";
import { guestActions } from "./features/codeshare/GuestIndicator";

const container = document.getElementById("root");
if (!container) throw new Error("Missing application root");
const root = createRoot(container);

type Page = {
  host: HostConnection;
  hello: HelloResult;
  key: number;
  target?: RemoteTarget;
  codeshare?: GuestSession;
  lost?: boolean;
  reveal?: string;
};
let local: {
  host: HostConnection;
  hello: HelloResult;
  remote?: RemoteUI;
  lastPath?: string;
};
let current: Page | undefined;
type Remote = Page & { target: RemoteTarget };
/**
 * The attached remote workspace: the page on screen, or kept open in the background
 * while the user works on the local host.
 */
let attached: Remote | undefined;
/** Re-attaches `attached` after its connection dropped. */
let follower: Retry | undefined;
let following: RetryStatus | undefined;
let sequence = 0;
let switching = false;
const buffers = new Map<string, Omit<PutRecoveryParams, "workspaceId">[]>();
/** View state (selected session, open tabs) a lost connection may not have stored. */
const views = new Map<string, Workspace["state"]>();
const LOCAL = "local";
const bufferKey = (target: RemoteTarget) =>
  target.profile.id + ":" + target.directory;
/** The SSH connection itself is gone and the host is not restoring it. */
class SshClosed extends Error {}

function blocking(title: string, detail?: ReactNode) {
  root.render(
    <>
      <main className={styles.blocking}>
        <AppMark size={44} />
        <h1>{title}</h1>
        {detail && <p>{detail}</p>}
      </main>
      <ToastList />
    </>,
  );
}

function render(page: Page) {
  current = page;
  const background = attached !== page ? attached : undefined;
  const remote: RemoteNavigation | undefined = local.remote && {
    local: local.remote,
    attached: page.target,
    background: background && {
      target: background.target,
      state: !background.lost
        ? "attached"
        : following?.phase === "stopped"
          ? "disconnected"
          : "reconnecting",
    },
    reveal: page.reveal,
    openRemote: (info, target) => attachRemote(info, target, true),
    returnLocal,
    workLocally,
    resumeRemote,
  };
  document.title = page.target
    ? `${page.target.profile.options.name} · Viscosity Code`
    : page.codeshare
      ? `Codeshare · ${page.codeshare.hostName} · Viscosity Code`
      : "Viscosity Code";
  root.render(
    <>
      <BackgroundLayer key={`background:${page.key}`} host={page.host} />
      <AppShell
        key={page.key}
        host={page.host}
        hello={page.hello}
        remote={page.codeshare ? undefined : remote}
        codeshare={page.codeshare}
      />
      {page.target && page.lost && (
        <ConnectionLost target={page.target} status={following} />
      )}
      {page.codeshare && page.lost && (
        <CodeshareLost session={page.codeshare} />
      )}
    </>,
  );
}
/** Redraws the page on screen after connection state changed underneath it. */
function refresh() {
  if (current && !switching) render(current);
}
function ConnectionLost({
  target,
  status,
}: {
  target: RemoteTarget;
  status?: RetryStatus;
}) {
  const stopped = !status || status.phase === "stopped";
  const locally = useAction(
    "remote.lost.workLocally",
    "Work Locally",
    "Remote",
    () => workLocally(),
  );
  const tryAgain = useAction(
    "remote.reconnect",
    "Reconnect Now",
    "Remote",
    () => (stopped ? reconnect(target) : follower?.now()),
  );
  const back = useAction(
    "remote.returnLocal",
    "Close Remote Connection",
    "Remote",
    () => returnLocal(),
  );
  const { name, helperMode } = target.profile.options;
  const title = `Connection to ${name} lost`;
  return (
    <>
      <ModalFrame label={title} cancel={() => {}}>
        <h2>{title}</h2>
        {status && (
          <>
            <p role="status">{describeRetry(status)}</p>
            <p>Last diagnostic: {status.error}</p>
          </>
        )}
        <p>
          {helperMode === "persistent"
            ? "This profile uses persistent mode: the remote service is meant to keep running on the server. This window checks what it reports when the connection returns."
            : "This profile uses session mode: the remote service stops when its SSH connection closes, and turns that were running are then shown as interrupted."}{" "}
          Unsaved buffers stay in memory until you reconnect or close Viscosity
          Code.
        </p>
        <Button variant="primary" onClick={locally}>
          Work Locally
        </Button>
        <Button onClick={tryAgain}>Reconnect Now</Button>
        <Button onClick={back}>Close Remote Connection</Button>
      </ModalFrame>
      <RemoteSecretPrompt />
    </>
  );
}
function CodeshareLost({ session }: { session: GuestSession }) {
  const tryAgain = useAction("share.reconnect", "Reconnect", "Codeshare", () =>
    reconnectCodeshare(session),
  );
  const leave = useAction("share.leaveLost", "Leave Session", "Codeshare", () =>
    leaveCodeshare(),
  );
  const title = `Connection to ${session.hostName} lost`;
  return (
    <ModalFrame label={title} cancel={() => {}}>
      <h2>{title}</h2>
      <p>
        You can reconnect for five minutes after the connection dropped, unless{" "}
        {session.hostName} removed you or stopped sharing. Edits that reached
        the host are kept there.
      </p>
      <Button variant="primary" onClick={tryAgain}>
        Reconnect
      </Button>
      <Button onClick={leave}>Leave</Button>
    </ModalFrame>
  );
}
async function openCodeshare(joined: ShareJoined, name: string) {
  if (!current?.target && !current?.codeshare)
    local.lastPath = workspaceStore.getState().workspace?.rootPath;
  const proxy = wsConnection(joined.url, joined.token);
  const host = guestConnection(proxy, local.host);
  try {
    const hello = await host.call("host.hello", {});
    if (hello.protocolVersion !== PROTOCOL_VERSION)
      throw new HostError("unsupported", "The host's protocol version differs");
    const workspace = await host.call("workspace.open", { path: joined.root });
    const previous = current?.codeshare ? current.host : undefined;
    if (previous && previous !== host) previous.close();
    flushSync(() => blocking(`Joining ${joined.hostName}`));
    workspaceStore.setState({ workspace: null, selectedPath: null });
    await loadWorkspaceSettings(workspace.id);
    workspaceStore.setState({ workspace, selectedPath: null });
    const codeshare: GuestSession = {
      guestId: joined.guestId,
      hostName: joined.hostName,
      root: workspace.rootPath,
      permissions: joined.permissions,
      name,
    };
    render({ host, hello, key: ++sequence, codeshare });
    proxy.onStateChange((state) => {
      if (state === "closed" && current?.host === host && !switching)
        render({ ...current, lost: true });
    });
    if (proxy.state === "closed" && current?.host === host)
      render({ ...current, lost: true });
  } catch (error) {
    proxy.close();
    throw error;
  }
}
async function reconnectCodeshare(session: GuestSession) {
  if (switching) return;
  switching = true;
  try {
    const joined = await local.host.call("share.reconnect", {});
    await openCodeshare(joined, session.name);
  } finally {
    switching = false;
  }
}
async function leaveCodeshare() {
  if (!current?.codeshare || switching) return;
  switching = true;
  try {
    const { host } = current;
    await local.host.call("share.leave", {}).catch(() => {});
    host.close();
    flushSync(() => blocking("Returning to your workspace"));
    workspaceStore.setState({ workspace: null, selectedPath: null });
    const values = (await connectSettings(local.host)) ?? {};
    await restoreWorkspace(local.host, values, local.lastPath ?? null);
    render({ host: local.host, hello: local.hello, key: ++sequence });
  } finally {
    switching = false;
  }
}
joinActions.joined = (joined, name) => openCodeshare(joined, name);
guestActions.leave = () => leaveCodeshare();
function rememberBuffers(key: string) {
  const dirty: Omit<PutRecoveryParams, "workspaceId">[] = [];
  for (const doc of editorStore.getState().documents.values()) {
    if (doc.loadState === "ready" && doc.dirty)
      dirty.push({
        path: doc.path,
        content: doc.model.getValue(),
        baseHash: doc.diskHash,
      });
  }
  if (dirty.length) buffers.set(key, dirty);
  const workspace = workspaceStore.getState().workspace;
  const view =
    current && workspace && latestWorkspaceState(current.host, workspace.id);
  if (view) views.set(key, view);
}
/** Gives a new connection what `rememberBuffers` kept; returns the workspace to show. */
async function replayBuffers(
  host: HostConnection,
  key: string,
  workspace: Workspace,
) {
  const saved = buffers.get(key) ?? [];
  await Promise.all(
    saved.map((record) =>
      host.call("recovery.put", { ...record, workspaceId: workspace.id }),
    ),
  );
  buffers.delete(key);
  const state = views.get(key);
  if (!state) return workspace;
  await host.call("workspace.saveState", { id: workspace.id, state });
  views.delete(key);
  return { ...workspace, state };
}
/** Asks the host to drop a helper attachment; a connection that is gone has none. */
const detach = (connectionId: string) =>
  local.host
    .call("servers.detach", { connectionId })
    .catch((error: unknown) => {
      if (asDiagnostic(error)?.kind !== "disconnected") showError(error);
    });
async function showLocal(reveal?: string) {
  workspaceStore.setState({ workspace: null, selectedPath: null });
  const values = (await connectSettings(local.host)) ?? {};
  await restoreWorkspace(local.host, values, local.lastPath ?? null);
  render({ host: local.host, hello: local.hello, key: ++sequence, reveal });
}
async function openWorkspace(host: HostConnection, target: RemoteTarget) {
  const workspace = await host.call("workspace.open", {
    path: target.directory,
  });
  return replayBuffers(host, bufferKey(target), workspace);
}
/** Puts a connected remote page on screen. Never leaves the blocking screen up. */
async function enter(
  page: Remote,
  workspace: Awaited<ReturnType<typeof openWorkspace>>,
) {
  flushSync(() => blocking("Opening remote workspace"));
  try {
    workspaceStore.setState({ workspace: null, selectedPath: null });
    await connectSettings(page.host);
    await loadWorkspaceSettings(workspace.id);
    workspaceStore.setState({ workspace, selectedPath: null });
    page.key = ++sequence;
    render(page);
  } catch (error) {
    await showLocal();
    throw error;
  }
}
/**
 * Connects to an attached helper and makes it the remote workspace, replacing a previous
 * one. With `show` false it stays in the background and the page on screen is kept.
 */
async function attachRemote(
  info: ServerAttached,
  target: RemoteTarget,
  show: boolean,
) {
  if (show && current !== attached)
    local.lastPath = workspaceStore.getState().workspace?.rootPath;
  const host = wsConnection(info.url, info.token);
  try {
    const hello = await host.call("host.hello", {});
    if (hello.protocolVersion !== PROTOCOL_VERSION)
      throw new HostError(
        "unsupported",
        "Remote host protocol version differs",
      );
    const page: Remote = {
      host,
      hello,
      key: 0,
      target: { ...target, directory: info.directory },
    };
    const workspace = show ? await openWorkspace(host, page.target) : undefined;
    const previous = attached;
    attached = page;
    follower?.stop();
    follower = following = undefined;
    previous?.host.close();
    // A workspace of another server is replaced: its helper attachment goes with it.
    if (previous && previous.target.connectionId !== target.connectionId)
      void detach(previous.target.connectionId);
    host.onStateChange((state) => {
      if (state === "closed") lose(host);
    });
    if (
      previous?.target.profile.id === target.profile.id &&
      restarted(previous.hello, hello)
    )
      showToast(
        `The remote service on ${target.profile.options.name} restarted while this window was disconnected. Turns that were running are shown as interrupted.`,
        { kind: "attention" },
      );
    if (workspace) await enter(page, workspace);
    if (host.state === "closed") lose(host);
  } catch (error) {
    // Once adopted, a dead connection is the follower's to restore.
    if (attached?.host !== host) host.close();
    throw error;
  }
}
function lose(host: HostConnection) {
  const page = attached;
  if (page?.host !== host || page.lost) return;
  if (current === page) rememberBuffers(bufferKey(page.target));
  page.lost = true;
  const { target } = page;
  follower?.stop();
  follower = retry({
    reason: "The connection to the remote service closed",
    // The host restores SSH and the helper with its own backoff; this follows it.
    attempt: async () => {
      const state = remoteStore.getState().states[target.profile.id];
      const cause = state?.diagnostic
        ? `${state.diagnostic.summary}: ${state.diagnostic.detail}`
        : undefined;
      if (!state || state.state === "disconnected")
        throw new SshClosed(cause ?? "The SSH connection is closed");
      if (state.state !== "connected")
        throw new Error(
          `The host is restoring the SSH connection${cause ? ` (${cause})` : ""}`,
        );
      const info = await local.host
        .call("servers.attach", {
          connectionId: state.connectionId,
          directory: target.directory,
        })
        .catch((error: unknown) => {
          const diagnostic = asDiagnostic(error);
          throw diagnostic
            ? new Error(`${diagnostic.summary}: ${diagnostic.detail}`)
            : error;
        });
      if (attached !== page) {
        // The workspace was closed during this attempt: nothing uses the attachment.
        if (attached?.target.connectionId !== state.connectionId)
          await detach(state.connectionId);
        return;
      }
      if (switching) throw new Error("Another view is being opened");
      switching = true;
      try {
        await attachRemote(
          info,
          { ...target, connectionId: state.connectionId },
          current === page,
        );
      } catch (error) {
        // Re-attached, but its workspace could not be shown: this follower is finished.
        if (attached === page) throw error;
        showError(error);
      } finally {
        switching = false;
      }
      refresh();
    },
    fatal: (error) => error instanceof SshClosed,
    onStatus: (status) => {
      following = status;
      refresh();
    },
  });
}
// Any change the host reports for the lost server may let the next attempt succeed.
remoteStore.subscribe((state, previous) => {
  const id = attached?.lost ? attached.target.profile.id : undefined;
  if (id && state.states[id] !== previous.states[id]) follower?.now();
});
async function reconnect(target: RemoteTarget) {
  if (switching || !local.remote) return;
  switching = true;
  try {
    const state = remoteStore.getState().states[target.profile.id];
    const connectionId =
      state && state.state !== "disconnected"
        ? state.connectionId
        : await local.remote.connect(target.profile);
    if (!connectionId) return;
    const info = await local.host.call("servers.attach", {
      connectionId,
      directory: target.directory,
    });
    await attachRemote(info, { ...target, connectionId }, true);
  } finally {
    switching = false;
  }
}
/** Shows the local host and keeps the remote workspace attached in the background. */
async function workLocally() {
  if (!attached || current !== attached || switching) return;
  switching = true;
  try {
    rememberBuffers(bufferKey(attached.target));
    flushSync(() => blocking("Switching to local host"));
    await showLocal();
  } finally {
    switching = false;
  }
}
/** Shows the remote workspace that was kept in the background. */
async function resumeRemote() {
  const page = attached;
  if (!page || current === page || page.lost || switching) return;
  switching = true;
  try {
    local.lastPath = workspaceStore.getState().workspace?.rootPath;
    await enter(page, await openWorkspace(page.host, page.target));
  } finally {
    switching = false;
  }
}
/** Closes the remote workspace, on screen or in the background. */
async function returnLocal(reveal?: string) {
  const page = attached;
  if (!page || switching) return;
  switching = true;
  try {
    const shown = current === page;
    if (shown) rememberBuffers(bufferKey(page.target));
    follower?.stop();
    attached = follower = following = undefined;
    await detach(page.target.connectionId);
    page.host.close();
    if (shown) {
      flushSync(() => blocking("Returning to local host"));
      await showLocal(reveal);
    } else if (current) render(current);
  } finally {
    switching = false;
  }
}

/** Connects the window to its own host and shows it. */
async function openLocal(
  host: HostConnection,
  path?: string,
  previous?: HelloResult,
) {
  const hello = await host.call("host.hello", {});
  if (!previous) performance.mark("viscosity.host.hello");
  if (hello.protocolVersion !== PROTOCOL_VERSION)
    throw new HostError(
      "unsupported",
      `The app expects protocol v${PROTOCOL_VERSION}. The host uses protocol v${hello.protocolVersion}.`,
    );
  const values = (await connectSettings(host)) ?? {};
  await restoreWorkspace(host, values, path ?? hello.launchPath);
  const workspace = workspaceStore.getState().workspace;
  if (workspace)
    workspaceStore.setState({
      workspace: await replayBuffers(host, LOCAL, workspace),
    });
  if (!previous) connectAppearance();
  local = {
    host,
    hello,
    remote: hello.capabilities.includes("remote")
      ? new RemoteUI(host)
      : undefined,
  };
  render({ host, hello, key: ++sequence });
  if (restarted(previous, hello))
    showToast(
      "The host restarted while this window was disconnected. Turns that were running are shown as interrupted.",
      { kind: "attention" },
    );
  if (host.kind === "ws") {
    const socket = host as WsConnection;
    socket.onStateChange((state) => {
      if (state === "closed") localLost(host);
    });
    if (socket.state === "closed") localLost(host);
  }
}
/** The window's own WebSocket host closed: say so and redial it with backoff. */
function localLost(host: HostConnection) {
  if (local.host !== host) return;
  const shown = current?.host === host;
  const path = shown
    ? workspaceStore.getState().workspace?.rootPath
    : local.lastPath;
  if (shown) rememberBuffers(LOCAL);
  else if (attached && current === attached)
    rememberBuffers(bufferKey(attached.target));
  // The SSH tunnel and a Codeshare session ran through this host.
  follower?.stop();
  const remote = attached;
  const remoteShown = current === remote;
  attached = follower = following = undefined;
  remote?.host.close();
  if (current?.codeshare) current.host.close();
  local.remote?.dispose();
  const previous = local.hello;
  retry({
    reason: "Host connection closed",
    attempt: async () => {
      const next = connect();
      if (!next)
        throw new HostError("not_found", "This window has no host address");
      await openLocal(next, path, previous).catch((error: unknown) => {
        next.close();
        throw error;
      });
      if (!remote) return;
      const { name } = remote.target.profile.options;
      if (restarted(previous, local.hello))
        showToast(
          `The remote workspace on ${name} was closed: the host that held its SSH connection restarted.`,
          { kind: "attention" },
        );
      else {
        // The same host may still hold the SSH connection: follow it as after a remote loss.
        remote.lost = false;
        attached = remote;
        lose(remote.host);
        if (remoteShown)
          showToast(
            `The host connection is back. The remote workspace on ${name} is being re-attached in the background.`,
          );
      }
    },
    // A rejected token or another protocol version does not get better by waiting.
    fatal: (error) =>
      !["unavailable", "timeout"].includes(HostError.from(error).code),
    onStatus: (status) =>
      blocking(
        "Host connection lost",
        <>
          {describeRetry(status)}
          <br />
          Last diagnostic: {status.error}
        </>,
      ),
  });
}

async function start() {
  let host: HostConnection | null = null;
  try {
    applyTheme(
      parseTheme(
        matchMedia("(prefers-color-scheme: dark)").matches
          ? monoDark
          : monoLight,
      ),
    );
    host = connect();
    if (!host) {
      blocking(
        "No host",
        "Open Viscosity Code from the desktop shell or use a host URL.",
      );
      return;
    }
    blocking("Connecting to host");
    await openLocal(host);
  } catch (error) {
    host?.close();
    const { code, message } = HostError.from(error);
    if (code === "unsupported") blocking("Protocol version mismatch", message);
    else {
      showError(error);
      blocking("Host unavailable", message);
    }
  }
}
void start();
