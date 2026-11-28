import { expect, test } from "vitest";
import {
  activeGroup,
  cycleTabs,
  newGroups,
  removeTab,
  reopenClosed,
  restoreGroups,
  selectTab,
  serializeGroups,
  splitRight,
} from "./groups";

test("opens, cycles, closes and reopens tabs", () => {
  const groups = selectTab(
    selectTab(newGroups(), "main", "/one"),
    "main",
    "/two",
  );
  expect(activeGroup(cycleTabs(groups, 1)).activePath).toBe("/one");
  expect(activeGroup(cycleTabs(cycleTabs(groups, 1), -1)).activePath).toBe(
    "/two",
  );
  const closed = removeTab(groups, "main", "/two");
  expect(activeGroup(closed).activePath).toBe("/one");
  expect(activeGroup(reopenClosed(closed)).tabs).toEqual(["/one", "/two"]);
});

test("splits to the right and restores layout without ephemeral comparison tabs", () => {
  const split = splitRight(
    selectTab(newGroups(), "main", "/workspace/a"),
    "right",
  );
  expect(split.sizes).toEqual([0.5, 0.5]);
  expect(split.groups.map(({ activePath }) => activePath)).toEqual([
    "/workspace/a",
    "/workspace/a",
  ]);
  expect(split.activeGroupId).toBe("right");
  const withDiff = selectTab(split, "right", "diff:/workspace/a");
  const saved = JSON.parse(JSON.stringify(serializeGroups(withDiff)));
  expect(
    restoreGroups(saved, (path) => path.startsWith("/workspace/")),
  ).toEqual(split);
  const removed = removeTab(split, "right", "/workspace/a");
  expect(removed.sizes).toEqual([1]);
  expect(removed.activeGroupId).toBe("main");
});

test("bounds the closed tab stack to twenty entries", () => {
  let groups = newGroups();
  for (let i = 0; i < 22; i++)
    groups = removeTab(selectTab(groups, "main", `/${i}`), "main", `/${i}`);
  expect(groups.closed).toHaveLength(20);
  expect(groups.closed[0]).toBe("/2");
  expect(activeGroup(reopenClosed(groups)).activePath).toBe("/21");
});

test("persists typed image and Markdown preview tabs and reads old text state", () => {
  const layout = selectTab(
    selectTab(newGroups(), "main", "image:/workspace/picture.png"),
    "main",
    "markdown-preview:/workspace/readme.md",
  );
  const saved = serializeGroups(layout);
  expect(saved.groups[0].tabs).toEqual([
    { kind: "image", path: "/workspace/picture.png" },
    { kind: "markdown-preview", path: "/workspace/readme.md" },
  ]);
  expect(
    restoreGroups(saved, (path) => path.startsWith("/workspace/")),
  ).toEqual(layout);
  expect(
    restoreGroups(
      { groups: [{ id: "main", tabs: ["/workspace/old.md"] }] },
      () => true,
    ).groups[0].tabs,
  ).toEqual(["/workspace/old.md"]);
});
