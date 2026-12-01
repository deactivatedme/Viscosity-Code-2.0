import { expect, test } from "vitest";
import type { AgentOverviewRow } from "../../protocol/generated/AgentOverviewRow";
import type { MilestoneStep } from "../../protocol/generated/MilestoneStep";
import {
  elapsedText,
  filesText,
  lines,
  merge,
  milestoneText,
  stateText,
  usageText,
} from "./model";
import { testResults } from "./TestResults";

function row(
  id: string,
  extra: Partial<AgentOverviewRow> = {},
): AgentOverviewRow {
  return {
    id,
    source: "standalone",
    role: null,
    sessionId: id,
    workspaceId: "w",
    workspaceName: "w",
    adapterId: "codex",
    adapterName: "Codex (CLI)",
    integration: "native-cli",
    model: null,
    task: null,
    environment: "box",
    cwd: "/w",
    worktree: null,
    branch: null,
    lifecycle: "running",
    statusDetail: null,
    missionId: null,
    missionTitle: null,
    missionStatus: null,
    taskKey: null,
    arenaId: null,
    url: null,
    actions: [],
    files: null,
    milestones: null,
    turnStartedAt: null,
    turnEndedAt: null,
    lastError: null,
    usage: null,
    validation: null,
    pendingPermission: null,
    createdAt: "2026-12-01T00:00:00Z",
    updatedAt: null,
    ...extra,
  };
}

const step = (
  name: MilestoneStep,
  reached: boolean,
  extra: { exitCode?: number | null } = {},
) => ({ step: name, reached, exitCode: extra.exitCode ?? null, verdict: null });

test("progress lists the steps reached out of the steps the pipeline has, never a percentage", () => {
  const pipeline = row("a", {
    milestones: [
      step("turn_started", true),
      step("first_output", true),
      step("committed", true),
      step("validated", true, { exitCode: 3 }),
      step("merged", false),
    ],
  });
  expect(milestoneText(pipeline)).toBe(
    "4 of 5 steps: started, first output, committed, validated (exit 3)",
  );
  expect(milestoneText(pipeline)).not.toMatch(/%/);
  expect(
    milestoneText(row("b", { milestones: [step("turn_started", false)] })),
  ).toBe("0 of 1 steps");
  // An agent without a pipeline has its state only.
  expect(milestoneText(row("c"))).toBeUndefined();
  expect(stateText(row("c", { lifecycle: "waiting_for_approval" }))).toBe(
    "Waiting for approval",
  );
  expect(
    stateText(row("d", { lifecycle: null, statusDetail: "running · working" })),
  ).toBe("running · working");
});

test("unknown values read Unavailable and elapsed time comes from the turn's own times", () => {
  const now = Date.parse("2026-12-01T00:10:05Z");
  const running = row("a", { turnStartedAt: "2026-12-01T00:00:00Z" });
  expect(elapsedText(running, now)).toBe("10m 5s");
  expect(
    elapsedText(
      row("b", {
        lifecycle: "completed",
        turnStartedAt: "2026-12-01T00:00:00Z",
        turnEndedAt: "2026-12-01T00:00:42Z",
      }),
      now,
    ),
  ).toBe("took 42s");
  expect(elapsedText(row("c"), now)).toBe("Unavailable");
  expect(usageText(row("c"))).toBe("Unavailable");
  expect(filesText(row("c"))).toBe("Unavailable");
  expect(
    usageText(
      row("d", {
        usage: {
          inputTokens: 1200,
          outputTokens: null,
          costUsd: 0.5,
          costProvenance: "estimated",
          acus: null,
        },
      }),
    ),
  ).toMatch(/^1\.2K in · \$0\.50 \(estimated\)$/);
  expect(
    filesText(
      row("e", {
        files: {
          root: "/w",
          base: "HEAD",
          truncated: true,
          files: [
            {
              path: "a",
              origPath: null,
              status: "M",
              additions: 1,
              deletions: 0,
            },
          ],
        },
      }),
    ),
  ).toBe("1+ files");
});

test("rows are grouped by mission and the store keeps one row per agent", () => {
  const rows = [
    row("s1"),
    row("m1", {
      missionId: "m",
      missionTitle: "Build",
      missionStatus: "running",
    }),
    row("m2", {
      missionId: "m",
      missionTitle: "Build",
      missionStatus: "running",
    }),
  ];
  expect(
    lines(rows).map((line) => ("heading" in line ? line.heading : line.id)),
  ).toEqual(["Mission · Build · running", "m1", "m2", "Other agents", "s1"]);
  expect(lines([row("s1")]).map((line) => line.id)).toEqual(["s1"]);
  // A refresh by id replaces rows in place, drops the ones the host no longer returns and
  // puts new agents first.
  const next = merge(
    rows,
    [row("m1", { lifecycle: "completed" }), row("new")],
    ["m1", "m2", "new"],
  );
  expect(next.map((item) => item.id)).toEqual(["new", "s1", "m1"]);
  expect(next[2].lifecycle).toBe("completed");
  // The next page goes after what is shown, without duplicates.
  expect(merge(rows, [row("s1"), row("old")]).map((item) => item.id)).toEqual([
    "s1",
    "m1",
    "m2",
    "old",
  ]);
});

test("test results are the recorded validation runs of the agents shown", () => {
  const run = {
    command: ["npm", "test"],
    exitCode: 1,
    outputTail: "1 failed",
    durationMs: 1500,
    timedOut: false,
  };
  expect(
    testResults([row("a"), row("b", { validation: run })]).map((r) => r.id),
  ).toEqual(["b"]);
});
