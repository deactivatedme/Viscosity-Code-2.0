import { expect, test } from "vitest";
import {
  activeTab,
  addTab,
  closePane,
  cycleTab,
  emptyLayout,
  renameTab,
  restoreLayout,
  selectTab,
  serializeLayout,
  splitPane,
} from "./layout";

const a = { ptyId: "a", name: "sh" };
const b = { ptyId: "b", name: "bash" };
const c = { ptyId: "c", name: "fish" };

test("creates, splits, renames, cycles and closes tabs and panes", () => {
  let layout = addTab(addTab(emptyLayout(), a), b);
  expect(activeTab(layout)?.id).toBe("b");
  layout = cycleTab(layout, 1);
  expect(activeTab(layout)?.id).toBe("a");
  expect(activeTab(cycleTab(layout, -1))?.id).toBe("b");
  layout = splitPane(layout, "a", "a", "c");
  expect(activeTab(layout)).toMatchObject({
    panes: ["a", "c"],
    activePaneId: "c",
    sizes: [0.5, 0.5],
  });
  layout = renameTab(layout, "a", " Project ");
  expect(activeTab(renameTab(layout, "a", "ignored OSC", false))?.name).toBe(
    "Project",
  );
  layout = closePane(selectTab(layout, "a", "a"), "a");
  expect(activeTab(layout)).toMatchObject({
    panes: ["c"],
    activePaneId: "c",
    sizes: [1],
  });
  expect(activeTab(closePane(layout, "c"))?.id).toBe("b");
});

test("restores layout and split sizes, drops stale panes and lists untracked sessions", () => {
  const layout = splitPane(addTab(emptyLayout(), a), "a", "a", "b");
  const stored = JSON.parse(JSON.stringify(serializeLayout(layout)));
  expect(restoreLayout(stored, [a, b])).toEqual(layout);
  const restored = restoreLayout(stored, [b, c]);
  expect(restored.tabs.map(({ panes }) => panes)).toEqual([["b"], ["c"]]);
  expect(activeTab(restored)).toMatchObject({ activePaneId: "b" });
  expect(restoreLayout(stored, [])).toEqual(emptyLayout());
});
