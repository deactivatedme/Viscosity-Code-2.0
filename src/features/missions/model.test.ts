import { describe, expect, it, test } from "vitest";
import type { MissionDetails } from "../../protocol/generated/MissionDetails";
import type { MissionTask } from "../../protocol/generated/MissionTask";
import {
  cleanStep,
  completionLabel,
  emptySpec,
  graph,
  logEvent,
  taskEvent,
  pullRequestBody,
  unapprovedMerges,
  words,
} from "./model";
import type { AuditEntry } from "../../protocol/generated/AuditEntry";

describe("mission view model", () => {
  it("places tasks at longest-path depths with stable plan order", () => {
    const view = graph([
      { key: "b", dependsOn: [] },
      { key: "d", dependsOn: ["a", "c"] },
      { key: "a", dependsOn: [] },
      { key: "c", dependsOn: ["b"] },
    ]);
    expect(view.columns).toEqual([["b", "a"], ["c"], ["d"]]);
    expect(view.edges).toEqual([
      { from: "a", to: "d" },
      { from: "c", to: "d" },
      { from: "b", to: "c" },
    ]);
  });
  it("replaces task snapshots and deduplicates persisted log events", () => {
    const first = { key: "a", position: 0, status: "pending" } as MissionTask;
    const data = { tasks: [first], log: [] } as unknown as MissionDetails;
    const updated = taskEvent(data, {
      missionId: "m",
      task: { ...first, status: "merged" },
    });
    const event = {
      missionId: "m",
      entry: {
        seq: 4,
        ts: "now",
        taskKey: "a",
        kind: "merged",
        message: "done",
      },
    };
    const next = logEvent(logEvent(updated, event), event);
    expect(next.tasks.map(({ status }) => status)).toEqual(["merged"]);
    expect(next.log).toEqual([event.entry]);
  });
  it("splits quoted words without expanding substitutions", () => {
    expect(
      words(`node --test 'one two' "three four" a\\ b "" '$HOME' $(pwd)`),
    ).toEqual([
      "node",
      "--test",
      "one two",
      "three four",
      "a b",
      "",
      "$HOME",
      "$(pwd)",
    ]);
    expect(words('run "a\\q"')).toEqual(["run", "a\\q"]);
    expect(() => words("cli 'unfinished")).toThrow("Unbalanced quotes");
    expect(() => words("cli \\")).toThrow("Trailing backslash");
  });

  it("sends a task's stated fields without blank rows", () => {
    const step = cleanStep({
      key: "t1",
      title: "T",
      description: "D",
      dependsOn: [],
      files: [],
      spec: {
        ...emptySpec(),
        scope: ["src", " ", ""],
        acceptance: ["passes", ""],
        priority: 2,
      },
    });
    expect(step.spec).toEqual({
      ...emptySpec(),
      scope: ["src"],
      acceptance: ["passes"],
      priority: 2,
    });
    expect(
      cleanStep({
        key: "t",
        title: "",
        description: "",
        dependsOn: [],
        files: [],
      }).spec,
    ).toEqual(emptySpec());
  });

  it("describes what finishes a task", () => {
    expect(completionLabel(null)).toBe("Mission default");
    expect(completionLabel({ kind: "review_approval" })).toBe(
      "Review approval",
    );
    expect(
      completionLabel({
        kind: "validation",
        argv: ["npm", "test"],
        timeoutSecs: 5,
      }),
    ).toBe("`npm test` exits with 0");
  });
});

describe("merge into base", () => {
  it("counts merged tasks with neither a reviewer's approval nor the user's", () => {
    const task = (key: string, status: string, verdict?: string) =>
      ({
        key,
        status,
        review: verdict ? { verdict, findings: [] } : null,
      }) as MissionTask;
    const merge = (taskKey: string, decision: string) =>
      ({ decision, detail: { taskKey } }) as unknown as AuditEntry;
    const tasks = [
      task("reviewed", "merged", "approve"),
      task("approved", "merged"),
      task("validated", "merged"),
      task("rejected-then-merged", "merged"),
      task("open", "implementing"),
    ];
    expect(
      unapprovedMerges(tasks, [
        merge("approved", "approved"),
        merge("rejected-then-merged", "rejected"),
      ]),
    ).toBe(2);
  });
});

test("a pull request body lists the merged tasks with their recorded validation", () => {
  const task = (title: string, status: MissionTask["status"], extra = {}) =>
    ({
      title,
      status,
      summary: null,
      validation: null,
      ...extra,
    }) as MissionTask;
  expect(
    pullRequestBody({ goal: " Add search " }, [
      task("Index", "merged", {
        summary: "Builds the index",
        validation: { exitCode: 0, timedOut: false },
      }),
      task("Draft", "failed"),
      task("UI", "merged"),
    ]),
  ).toBe(
    "Add search\n\n## Tasks\n- Index: Builds the index (validation exit 0)\n- UI",
  );
  expect(pullRequestBody({ goal: "Only goal" }, [])).toBe("Only goal");
});
