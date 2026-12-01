import { describe, expect, it } from "vitest";
import { draft, edits, offerRows, preselected } from "./handoffOffer";
import type { RoutingResult } from "../../protocol/generated/RoutingResult";

const result: RoutingResult = {
  ranked: [
    { adapterId: "api:team", name: "Team API", metered: true, reasons: [] },
    {
      adapterId: "claude-code",
      name: "Claude Code",
      metered: false,
      reasons: [],
    },
  ],
  excluded: [
    {
      adapterId: "codex",
      name: "Codex",
      metered: false,
      reason: "the session's current agent",
    },
  ],
};

describe("handoff offer", () => {
  it("keeps metered accounts out of a fallback offer unless the policy allows them", () => {
    const offer = offerRows(result, false, false);
    expect(offer.ranked.map((row) => row.adapterId)).toEqual(["claude-code"]);
    expect(offer.excluded.map((row) => [row.adapterId, row.reason])).toEqual([
      ["codex", "the session's current agent"],
      ["api:team", "metered accounts are off in the fallback settings"],
    ]);
    expect(offerRows(result, false, true).ranked).toHaveLength(2);
    expect(offerRows(result, true, false).ranked).toHaveLength(2);
  });

  it("never preselects a metered account or one whose sign-in is unknown", () => {
    expect(preselected(result)).toBe("claude-code");
    expect(preselected({ ranked: [result.ranked[0]], excluded: [] })).toBe(
      undefined,
    );
    const unknown = {
      adapterId: "claude-acp",
      name: "Claude",
      metered: false,
      reasons: ["not metered", "sign-in state unknown"],
    };
    expect(preselected({ ranked: [unknown], excluded: [] })).toBe(undefined);
    expect(
      preselected({ ranked: [unknown, result.ranked[1]], excluded: [] }),
    ).toBe("claude-code");
  });

  it("sends what the user wrote, one item per line", () => {
    const value = draft({
      version: 2,
      objective: "Fix it",
      acceptanceCriteria: [],
      relevantFiles: [],
      completedSteps: [],
      remainingWork: [],
      tests: [],
      knownFailures: [],
      decisions: [],
      nextActions: [],
    });
    expect(value.requirements).toBe("");
    expect(
      edits({ ...value, acceptanceCriteria: "Tests pass\n\n  Lint is clean " }),
    ).toEqual({
      objective: "Fix it",
      requirements: "",
      acceptanceCriteria: ["Tests pass", "Lint is clean"],
      decisions: [],
      nextActions: [],
    });
  });
});
