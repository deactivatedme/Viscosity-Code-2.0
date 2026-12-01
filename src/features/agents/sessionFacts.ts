import type { AdapterDescriptor } from "../../protocol/generated/AdapterDescriptor";
import type { AgentSession } from "../../protocol/generated/AgentSession";
import type { CapabilityManifest } from "../../protocol/generated/CapabilityManifest";
import type { CapabilitySupport } from "../../protocol/generated/CapabilitySupport";
import type { SessionLifecycle } from "../../protocol/generated/SessionLifecycle";

/** The manifest's capabilities in the owner's order. */
export const capabilityLabels: Record<keyof CapabilityManifest, string> = {
  authentication: "Authentication",
  modelDiscovery: "Model discovery",
  sessionCreation: "Session creation",
  sessionResumption: "Session resumption",
  streamingResponses: "Streaming responses",
  toolExecutionEvents: "Tool execution events",
  filesystemOperations: "Filesystem operations",
  terminalCommands: "Terminal commands",
  approvalRequests: "Approval requests",
  cancellation: "Cancellation",
  conversationHistory: "Conversation history",
  usageReporting: "Usage reporting",
  remoteExecution: "Remote execution",
  subagents: "Subagents",
  mcpSupport: "MCP support",
};

const supportText: Record<CapabilitySupport, string> = {
  supported: "Supported",
  unsupported: "Unavailable",
  "per-session": "Decided when a session starts",
};

export type CapabilityRow = {
  key: keyof CapabilityManifest;
  label: string;
  support: CapabilitySupport;
  text: string;
};

/**
 * The capabilities to show for an agent. A session's settled values replace the
 * adapter's `per-session` ones. A host that predates the manifest reports nothing.
 */
export function capabilityRows(
  manifest: CapabilityManifest | undefined,
  settled?: CapabilityManifest,
): CapabilityRow[] {
  if (!manifest) return [];
  return (Object.keys(capabilityLabels) as (keyof CapabilityManifest)[]).map(
    (key) => {
      const support = settled?.[key] ?? manifest[key] ?? "unsupported";
      return {
        key,
        label: capabilityLabels[key],
        support,
        text: supportText[support],
      };
    },
  );
}

export const lifecycleLabels: Record<SessionLifecycle, string> = {
  created: "Created",
  connecting: "Connecting",
  running: "Running",
  waiting_for_approval: "Waiting for approval",
  paused: "Paused",
  interrupted: "Interrupted",
  recovering: "Recovering",
  completed: "Completed",
  failed: "Failed",
  cancelled: "Cancelled",
};

const statusLabels: Record<AgentSession["status"], string> = {
  idle: "Idle",
  running: "Running",
  awaitingPermission: "Awaiting permission",
  interrupted: "Interrupted",
  error: "Error",
};

/**
 * The lifecycle to show for a session. `recovering` is this client's own state: it is
 * reading the events it missed, so what the host last said is not yet what is on screen.
 * A host that predates the field reports none: nothing is invented for it.
 */
export function shownLifecycle(
  session: Pick<AgentSession, "lifecycle">,
  recovering: boolean,
): SessionLifecycle | undefined {
  return recovering ? "recovering" : (session.lifecycle ?? undefined);
}

/** The lifecycle's label, or the status label when the host reports no lifecycle. */
export function lifecycleText(
  session: Pick<AgentSession, "lifecycle" | "status">,
  recovering: boolean,
) {
  const lifecycle = shownLifecycle(session, recovering);
  return lifecycle ? lifecycleLabels[lifecycle] : statusLabels[session.status];
}

/**
 * The status bar's note for an ACP agent: none reports limits; one that reports a turn's
 * usage shows it on the turn.
 */
export function usageNote(manifest: CapabilityManifest | undefined) {
  return manifest?.usageReporting === "supported"
    ? "Limits unavailable for this agent"
    : "Usage unavailable for this agent";
}

/** "Local", or the server's name, with the machine's own name when the host reports it. */
export function environmentLabel(
  session: Pick<AgentSession, "environment">,
  server: string | undefined,
) {
  const place = server ?? "Local";
  return session.environment ? `${place} · ${session.environment}` : place;
}

export const ON_TRUST =
  "This agent manages its own permissions. It is accepted on trust: the app cannot check that it asks before changing files.";

/**
 * Whether a role that must not write unasked (planner, reviewer) is given to an agent in
 * `agent-managed` mode: the host cannot verify what the agent's own configuration allows.
 * Without `mode`, the mode the host picks for a shadow review is used.
 */
export function onTrust(
  descriptor:
    Pick<AdapterDescriptor, "permissionModes" | "defaultMode"> | undefined,
  mode?: string,
) {
  if (!descriptor) return false;
  const chosen =
    mode ??
    descriptor.permissionModes.find(({ id }) =>
      ["plan", "read-only", "read_only"].includes(id),
    )?.id ??
    descriptor.defaultMode;
  return chosen === "agent-managed";
}
