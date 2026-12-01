import { SingleFlight } from "../../host/singleFlight";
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
  writer: SingleFlight<Workspace["state"]>;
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
    pending = {
      state: workspace.state,
      queued: false,
      writer: new SingleFlight(
        (state) =>
          host.call("workspace.saveState", { id: workspace.id, state }),
        (_previous, next) => next,
        showError,
      ),
    };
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

/** The newest state this window set for a workspace over `host`, saved or not. */
export function latestWorkspaceState(host: HostConnection, id: string) {
  return sessions.get(host)?.get(id)?.state;
}

export async function flushWorkspaceState(host: HostConnection, id: string) {
  const pending = sessions.get(host)?.get(id);
  if (!pending?.queued) return pending?.writer.drained();
  pending.queued = false;
  clearTimeout(pending.timer);
  return pending.writer.push(pending.state);
}
