import type { AuditEntry } from "../../protocol/generated/AuditEntry";

/** Filter groups of the Audit view: each names the actions the host records for it. */
export const actionGroups: Record<string, readonly string[]> = {
  Permissions: ["agent.permission"],
  Git: [
    "git.discard",
    "git.commitAmend",
    "git.worktreeRemove",
    "git.merge",
    "git.push",
    "github.prCreate",
  ],
  Missions: [
    "mission.plan",
    "mission.merge",
    "mission.scope",
    "mission.discard",
    "mission.delete",
  ],
  Servers: [
    "server.connect",
    "server.disconnect",
    "server.hostKeyTrust",
    "server.hostKeyForget",
    "daemon.stop",
    "daemon.uninstall",
    "daemon.lifecycle",
  ],
  Credentials: ["credential.create", "credential.update", "credential.delete"],
  Spending: ["metered.consent", "metered.limitOverride", "devin.createSession"],
  Agents: [
    "agent.handoff",
    "agent.environment",
    "process.stop",
    "process.restart",
  ],
  // What Codeshare guests commit, delete or send (actor guest:<id>).
  Guests: ["git.commit", "git.commitAll", "fs.delete", "agents.send"],
};

const actionLabels: Record<string, string> = {
  "agent.permission": "Agent permission",
  "agent.handoff": "Handoff",
  "agent.environment": "Agent environment",
  "git.discard": "Discard changes",
  "git.commitAmend": "Amend commit",
  "git.worktreeRemove": "Remove worktree",
  "git.merge": "Merge",
  "git.push": "Push",
  "github.prCreate": "Create pull request",
  "git.commit": "Commit",
  "git.commitAll": "Commit all",
  "fs.delete": "Delete file",
  "agents.send": "Send prompt",
  "mission.plan": "Mission plan",
  "mission.merge": "Mission merge",
  "mission.scope": "Out-of-scope changes",
  "mission.discard": "Discard mission",
  "mission.delete": "Delete mission",
  "server.connect": "Connect",
  "server.disconnect": "Disconnect",
  "server.hostKeyTrust": "Trust host key",
  "server.hostKeyForget": "Forget host key",
  "daemon.stop": "Stop remote service",
  "daemon.uninstall": "Uninstall remote service",
  "daemon.lifecycle": "Daemon",
  "credential.create": "Add credential",
  "credential.update": "Change credential",
  "credential.delete": "Delete credential",
  "metered.consent": "Metered account consent",
  "metered.limitOverride": "Spending limit override",
  "devin.createSession": "Start Devin session",
  "process.stop": "Stop process",
  "process.restart": "Restart process",
};

export function actionLabel(action: string) {
  return actionLabels[action] ?? action;
}

/** `user`, `host`, or the guest named by `guest:<id>`. */
export function actorLabel(actor: string) {
  if (actor === "user") return "User";
  if (actor === "host") return "Host";
  return actor.startsWith("guest:") ? `Guest ${actor.slice(6)}` : actor;
}

const decisionLabels: Record<string, string> = {
  allow: "Allowed",
  deny: "Denied",
  approved: "Approved",
  rejected: "Rejected",
  executed: "Done",
  failed: "Failed",
  withheld: "Withheld",
  started: "Started",
  stopped: "Stopped",
  trusted_once: "Trusted once",
  trusted_and_saved: "Trusted and saved",
};

export function decisionLabel(decision: string) {
  return decisionLabels[decision] ?? decision;
}

/** One line of what was decided: the tool or request title, a path, a branch. */
export function summary(entry: AuditEntry) {
  const detail = (entry.detail ?? {}) as Record<string, unknown>;
  const text = (value: unknown) =>
    typeof value === "string" && value ? value : undefined;
  const parts = [
    text(detail.tool),
    text(detail.title),
    Array.isArray(detail.paths) ? detail.paths.join(", ") : undefined,
    text(detail.branch),
    text(detail.path),
    text(detail.target),
    text(detail.alias) ?? text(detail.accountAlias),
    text(detail.mission),
    text(detail.error),
  ].filter(Boolean);
  return parts.join(" · ");
}

/** The start of a local calendar day as RFC 3339, or undefined for an empty input. */
export function dayStart(value: string, offsetDays = 0) {
  if (!value) return undefined;
  const [year, month, day] = value.split("-").map(Number);
  if (!year || !month || !day) return undefined;
  return new Date(year, month - 1, day + offsetDays).toISOString();
}
