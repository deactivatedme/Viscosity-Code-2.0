import type { HostConnection } from "../../host/connection";
import type { JsonValue } from "../../protocol/generated/serde_json/JsonValue";
import type { Workspace } from "../../protocol/generated/Workspace";
import { showError } from "../../shell/toasts";

export function objectState(value: unknown): Record<string, JsonValue> {
  return value && typeof value === "object" && !Array.isArray(value)
    ? (value as Record<string, JsonValue>)
    : {};
}

interface Pending {
  state: Workspace["state"];
  timer?: ReturnType<typeof setTimeout>;
  write?: Promise<void>;
  queued: boolean;
}
const sessions = new WeakMap<HostConnection, Map<string, Pending>>();

export function updateWorkspaceState(
  host: HostConnection,
  workspace: Workspace,
  key: string,
  value: JsonValue,
) {
  let workspaces = sessions.get(host);
  if (!workspaces) {
    workspaces = new Map();
    sessions.set(host, workspaces);
  }
  let pending = workspaces.get(workspace.id);
  if (!pending) {
    pending = { state: workspace.state, queued: false };
    workspaces.set(workspace.id, pending);
  }
  pending.state = { ...objectState(pending.state), [key]: value };
  pending.queued = true;
  clearTimeout(pending.timer);
  pending.timer = setTimeout(
    () => void flushWorkspaceState(host, workspace.id),
    500,
  );
}

export async function flushWorkspaceState(host: HostConnection, id: string) {
  const pending = sessions.get(host)?.get(id);
  if (!pending?.queued) return pending?.write;
  pending.queued = false;
  clearTimeout(pending.timer);
  const state = pending.state;
  const write = () =>
    host.call("workspace.saveState", { id, state }).then(() => {}, showError);
  const task = pending.write ? pending.write.then(write) : write();
  pending.write = task;
  await task;
  if (pending.write === task) pending.write = undefined;
}
