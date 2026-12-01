import { expect, test } from "vitest";
import type { AuditEntry } from "../../protocol/generated/AuditEntry";
import {
  actionGroups,
  actionLabel,
  actorLabel,
  dayStart,
  decisionLabel,
  summary,
} from "./model";

const entry = (detail: AuditEntry["detail"]): AuditEntry => ({
  id: 1,
  ts: "2026-12-01T10:00:00.000000000Z",
  actor: "user",
  action: "agent.permission",
  subject: "session",
  decision: "deny",
  detail,
  sessionId: "session",
  workspaceId: "w",
});

test("labels name the actor and the decision", () => {
  expect(actorLabel("user")).toBe("User");
  expect(actorLabel("host")).toBe("Host");
  expect(actorLabel("guest:g1")).toBe("Guest g1");
  expect(decisionLabel("deny")).toBe("Denied");
  expect(decisionLabel("unknown")).toBe("unknown");
});

test("the summary shows what was decided about, without empty parts", () => {
  expect(summary(entry({ tool: "Run command", title: "rm -rf build" }))).toBe(
    "Run command · rm -rf build",
  );
  expect(summary(entry({ paths: ["a.txt", "b.txt"], error: "" }))).toBe(
    "a.txt, b.txt",
  );
  expect(summary(entry(null))).toBe("");
});

test("date filters cover whole local days", () => {
  expect(dayStart("")).toBeUndefined();
  expect(dayStart("2026-12-01")).toBe(new Date(2026, 11, 1).toISOString());
  expect(dayStart("2026-12-31", 1)).toBe(new Date(2027, 0, 1).toISOString());
});

test("every action with a label is reachable from a Kind filter", () => {
  const grouped = new Set(Object.values(actionGroups).flat());
  for (const action of [
    "git.commit",
    "git.commitAll",
    "fs.delete",
    "agents.send",
    "agent.permission",
  ])
    expect(grouped.has(action), action).toBe(true);
  expect(actionLabel("agents.send")).toBe("Send prompt");
});
