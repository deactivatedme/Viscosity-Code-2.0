import { expect, test } from "vitest";
import { readLayouts, withLayout, withoutLayout } from "./layouts";
import type { SavedLayout } from "./layouts";

const review: SavedLayout = {
  sidebarWidth: 300,
  sidebarCollapsed: false,
  agentPanelWidth: 520,
  agentPanelVisible: true,
  sidebarView: "git",
  terminalVisible: false,
  bottomPanel: "problems",
};

test("named layouts are saved, read back from workspace state and deleted", () => {
  const saved = withLayout({}, "Review", review);
  const focus = { ...review, sidebarCollapsed: true, bottomPanel: null };
  const both = withLayout(saved, "Focus", focus);
  // The workspace state round-trips through JSON on the host.
  const state = JSON.parse(
    JSON.stringify({ tabs: [], layouts: both }),
  ) as unknown;
  expect(readLayouts(state)).toEqual({ Review: review, Focus: focus });
  expect(withLayout(both, "Review", focus).Review).toEqual(focus);
  expect(Object.keys(withoutLayout(both, "Review"))).toEqual(["Focus"]);
});

test("damaged or missing layouts are skipped, never guessed", () => {
  expect(readLayouts(undefined)).toEqual({});
  expect(readLayouts({ layouts: [1] })).toEqual({});
  expect(
    readLayouts({
      layouts: {
        Good: review,
        NoWidth: { ...review, sidebarWidth: "wide" },
        BadPanel: { ...review, bottomPanel: "logs" },
      },
    }),
  ).toEqual({ Good: review });
});
