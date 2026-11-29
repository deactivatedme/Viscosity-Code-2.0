import type { AgentAdapterInfo } from "../../protocol/generated/AgentAdapterInfo";

/** The direct CLI integrations; listed only when `agents.showCliIntegrations` is on. */
export const cliIntegrations: Readonly<Record<string, string>> = {
  "claude-code": "claude-acp",
  codex: "codex-acp",
};

export function isCliIntegration(id: string) {
  return Object.hasOwn(cliIntegrations, id);
}

/** Adapters a picker may offer: each agent once over ACP, plus CLI when enabled. */
export function visibleAdapters<T extends Pick<AgentAdapterInfo, "descriptor">>(
  adapters: readonly T[],
  showCli: boolean,
) {
  return adapters.filter(
    ({ descriptor }) => showCli || !isCliIntegration(descriptor.id),
  );
}

/**
 * Read-time migration for the stored default: a CLI id resolves to its ACP
 * counterpart unless the CLI integrations are enabled.
 */
export function resolveAdapterId(id: string, showCli: boolean) {
  return !showCli && isCliIntegration(id) ? cliIntegrations[id] : id;
}

export type Availability =
  | { kind: "ready"; text: string }
  | { kind: "signIn"; text: string }
  | { kind: "install"; text: string; packageName: string }
  | { kind: "needsNode"; text: string }
  | { kind: "missing"; text: string };

/** One-line status for agent rows and the picker. */
export function availability({
  descriptor,
  status,
}: AgentAdapterInfo): Availability {
  if (!status.installed) {
    const hint = status.installHint;
    if (hint?.kind === "npm_package") {
      if (hint.nodeRequired)
        return {
          kind: "needsNode",
          text: "Adapter not installed · Node.js is required to install it",
        };
      return {
        kind: "install",
        text: "Adapter not installed",
        packageName: hint.package,
      };
    }
    if (descriptor.npmPackage)
      return {
        kind: "install",
        text: "Adapter not installed",
        packageName: descriptor.npmPackage,
      };
    return { kind: "missing", text: "Not installed" };
  }
  if (status.auth.state === "authenticated")
    return {
      kind: "ready",
      text: `Signed in${status.auth.plan ? " · " + status.auth.plan : ""}`,
    };
  if (status.auth.state === "unauthenticated")
    return { kind: "signIn", text: "Not signed in" };
  return {
    kind: "ready",
    text: status.version ? `Installed · ${status.version}` : "Installed",
  };
}

/**
 * Picker order: signed in first, then installed with unknown or missing sign-in.
 * Agents whose adapter or CLI is not installed go to `more`, except the
 * session's current agent, which always stays in the main list.
 */
export function groupAgents<T extends AgentAdapterInfo>(
  agents: readonly T[],
  currentId?: string,
) {
  const rank = ({ status }: T) =>
    status.auth.state === "authenticated" ? 0 : 1;
  const usable = agents
    .filter((item) => item.status.installed || item.descriptor.id === currentId)
    .map((item, index) => ({ item, index }))
    .sort(
      (a, b) =>
        Number(!a.item.status.installed) - Number(!b.item.status.installed) ||
        rank(a.item) - rank(b.item) ||
        a.index - b.index,
    )
    .map(({ item }) => item);
  const more = agents.filter(
    (item) => !item.status.installed && item.descriptor.id !== currentId,
  );
  return { usable, more };
}
