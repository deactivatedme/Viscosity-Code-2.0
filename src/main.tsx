import { AppMark } from "./design/AppMark";
import { createRoot } from "react-dom/client";
import { flushSync } from "react-dom";
import type { ReactNode } from "react";
import "./design/base.css";
import { applyTheme, parseTheme } from "./design/theme";
import clay from "./design/themes/clay.json";
import clayDark from "./design/themes/clay-dark.json";
import { BackgroundLayer } from "./features/background/BackgroundLayer";
import { editorStore } from "./features/editor/documents";
import { RemoteUI, remoteStore } from "./features/remote/RemoteUI";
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
import { workspaceStore } from "./features/workspace/workspaceStore";
import { connect } from "./host/connect";
import { HostError } from "./host/connection";
import type { HostConnection } from "./host/connection";
import { wsConnection } from "./host/wsConnection";
import type { WsConnection } from "./host/wsConnection";
import type { HelloResult } from "./protocol/generated/HelloResult";
import type { ServerAttached } from "./protocol/generated/ServerAttached";
import type { PutRecoveryParams } from "./protocol/generated/PutRecoveryParams";
import { PROTOCOL_VERSION } from "./protocol/methods";
import { AppShell, restoreWorkspace } from "./shell/AppShell";
import { showError, ToastList } from "./shell/toasts";
import { useAction } from "./shell/useAction";
import { Button } from "./design/primitives/controls";
import { ModalFrame } from "./design/primitives/Dialog";
import styles from "./shell/shell.module.css";

const container = document.getElementById("root");
if (!container) throw new Error("Missing application root");
const root = createRoot(container);

type Page = {
  host: HostConnection;
  hello: HelloResult;
  key: number;
  target?: RemoteTarget;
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
let sequence = 0;
let switching = false;
const buffers = new Map<string, Omit<PutRecoveryParams, "workspaceId">[]>();

function blocking(title: string, detail?: ReactNode) {
  root.render(
    <>
      <main className={styles.blocking}>
        <AppMark size={44} tile />
        <h1>{title}</h1>
        {detail && <p>{detail}</p>}
      </main>
      <ToastList />
    </>,
  );
}

function render(page: Page) {
  current = page;
  const remote: RemoteNavigation | undefined = local.remote && {
    local: local.remote,
    attached: page.target,
    reveal: page.reveal,
    openRemote,
    returnLocal,
  };
  document.title = page.target
    ? `${page.target.profile.options.name} · Viscosity Code`
    : "Viscosity Code";
  root.render(
    <>
      <BackgroundLayer key={`background:${page.key}`} host={page.host} />
      <AppShell
        key={page.key}
        host={page.host}
        hello={page.hello}
        remote={remote}
      />
      {page.target && page.lost && <ConnectionLost target={page.target} />}
    </>,
  );
}
function ConnectionLost({ target }: { target: RemoteTarget }) {
  const tryAgain = useAction("remote.reconnect", "Reconnect", "Remote", () =>
    reconnect(target),
  );
  const back = useAction(
    "remote.returnLocal",
    "Return to Local",
    "Remote",
    () => returnLocal(),
  );
  const title = `Connection to ${target.profile.options.name} lost`;
  return (
    <>
      <ModalFrame label={title} cancel={() => {}}>
        <h2>{title}</h2>
        <p>
          Unsaved buffers stay in memory until you reconnect or close Viscosity
          Code.
        </p>
        <Button variant="primary" onClick={tryAgain}>
          Reconnect
        </Button>
        <Button onClick={back}>Return to Local</Button>
      </ModalFrame>
      <RemoteSecretPrompt />
    </>
  );
}
function rememberBuffers(target: RemoteTarget) {
  const dirty: Omit<PutRecoveryParams, "workspaceId">[] = [];
  for (const doc of editorStore.getState().documents.values()) {
    if (doc.loadState === "ready" && doc.dirty)
      dirty.push({
        path: doc.path,
        content: doc.model.getValue(),
        baseHash: doc.diskHash,
      });
  }
  if (dirty.length)
    buffers.set(target.profile.id + ":" + target.directory, dirty);
}
async function openRemote(info: ServerAttached, target: RemoteTarget) {
  if (!current?.target)
    local.lastPath = workspaceStore.getState().workspace?.rootPath;
  const host = wsConnection(info.url, info.token);
  try {
    const hello = await host.call("host.hello", {});
    if (hello.protocolVersion !== PROTOCOL_VERSION)
      throw new HostError(
        "unsupported",
        "Remote host protocol version differs",
      );
    const workspace = await host.call("workspace.open", {
      path: info.directory,
    });
    const bufferKey = target.profile.id + ":" + target.directory;
    const saved = buffers.get(bufferKey) ?? [];
    if (saved.length) {
      await Promise.all(
        saved.map((record) =>
          host.call("recovery.put", { ...record, workspaceId: workspace.id }),
        ),
      );
      buffers.delete(bufferKey);
    }
    const previous = current?.target ? current.host : undefined;
    if (previous) previous.close();
    flushSync(() => blocking("Opening remote workspace"));
    workspaceStore.setState({ workspace: null, selectedPath: null });
    await connectSettings(host);
    await loadWorkspaceSettings(workspace.id);
    workspaceStore.setState({ workspace, selectedPath: null });
    render({ host, hello, key: ++sequence, target });
    host.onStateChange((state) => {
      if (state === "closed" && current?.host === host && !switching) {
        rememberBuffers(target);
        render({ ...current, lost: true });
      }
    });
    if (host.state === "closed" && current?.host === host)
      render({ ...current, lost: true });
  } catch (error) {
    host.close();
    throw error;
  }
}
async function reconnect(target: RemoteTarget) {
  if (switching || !local.remote) return;
  switching = true;
  try {
    rememberBuffers(target);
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
    await openRemote(info, { ...target, connectionId });
  } finally {
    switching = false;
  }
}
async function returnLocal(reveal?: string) {
  if (!current?.target || switching) return;
  switching = true;
  try {
    const { target, host } = current;
    rememberBuffers(target);
    await local.host
      .call("servers.detach", { connectionId: target.connectionId })
      .catch((error: unknown) => {
        const details = HostError.from(error).details;
        if (!(
          details &&
          typeof details === "object" &&
          "kind" in details &&
          details.kind === "disconnected"
        ))
          showError(error);
      });
    host.close();
    flushSync(() => blocking("Returning to local host"));
    workspaceStore.setState({ workspace: null, selectedPath: null });
    const values = (await connectSettings(local.host)) ?? {};
    await restoreWorkspace(local.host, values, local.lastPath ?? null);
    render({ host: local.host, hello: local.hello, key: ++sequence, reveal });
  } finally {
    switching = false;
  }
}

async function start() {
  let host: HostConnection | null = null;
  try {
    applyTheme(
      parseTheme(
        matchMedia("(prefers-color-scheme: dark)").matches ? clayDark : clay,
      ),
      undefined,
      null,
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
    const hello = await host.call("host.hello", {});
    performance.mark("viscosity.host.hello");
    if (hello.protocolVersion !== PROTOCOL_VERSION) {
      host.close();
      blocking(
        "Protocol version mismatch",
        `The app expects protocol v${PROTOCOL_VERSION}. The host uses protocol v${hello.protocolVersion}.`,
      );
      return;
    }
    const values = (await connectSettings(host)) ?? {};
    await restoreWorkspace(host, values, hello.launchPath);
    connectAppearance();
    if (host.kind === "ws") {
      const socket = host as WsConnection;
      if (socket.state === "closed")
        throw new HostError("unavailable", "Host connection closed");
      socket.onStateChange((state) => {
        if (state === "closed")
          showError(new HostError("unavailable", "Host connection closed"));
      });
    }
    local = {
      host,
      hello,
      remote: hello.capabilities.includes("remote")
        ? new RemoteUI(host)
        : undefined,
    };
    render({ host, hello, key: ++sequence });
    if (host.kind === "tauri" && "smokePlan" in hello) {
      const { startDesktopSmoke } = await import("./smoke/desktop");
      void startDesktopSmoke(hello.smokePlan).catch(console.error);
    }
  } catch (error) {
    host?.close();
    showError(error);
    blocking("Host unavailable", HostError.from(error).message);
  }
}
void start();
