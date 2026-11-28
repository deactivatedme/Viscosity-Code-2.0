import { expect, test } from "vitest";
import type { DirEntry } from "../../protocol/generated/DirEntry";
import {
  affectedParents,
  applyRead,
  collapseAll,
  newTree,
  toggleDirectory,
  visibleRows,
} from "./treeModel";

const root = "/repo";
const src = "/repo/src";
const main = "/repo/src/main.ts";
const readme = "/repo/README.md";
const entry = (path: string, kind: DirEntry["kind"]): DirEntry => ({
  path,
  name: path.split("/").at(-1)!,
  kind,
  size: 0,
  mtimeMs: 0,
});
const directories = [entry(src, "dir"), entry(readme, "file")];

test("flattens lazily read children under visible expanded rows", () => {
  let model = applyRead(newTree(root, [], "/"), root, directories);
  model = applyRead(toggleDirectory(model, src), src, [entry(main, "file")]);
  expect(
    visibleRows(model).map(({ entry, depth }) => [entry.path, depth]),
  ).toEqual([
    [src, 0],
    [main, 1],
    [readme, 0],
  ]);
  expect(
    visibleRows(collapseAll(model)).map(({ entry }) => entry.path),
  ).toEqual([src, readme]);
});

test("a re-read preserves expansion and selection until an entry disappears", () => {
  let model = applyRead(newTree(root, [src], "/"), root, directories);
  model = { ...applyRead(model, src, [entry(main, "file")]), selected: main };
  model = applyRead(model, root, [...directories, entry("/repo/new", "file")]);
  expect(model.selected).toBe(main);
  expect(model.expanded.has(src)).toBe(true);
  model = applyRead(model, root, [entry(readme, "file")]);
  expect(model.selected).toBeNull();
  expect(model.expanded.has(src)).toBe(false);
  expect(model.children.has(src)).toBe(false);
});

test("identifies only directly affected loaded parents", () => {
  const model = applyRead(
    applyRead(newTree(root, [src], "/"), root, directories),
    src,
    [entry(main, "file")],
  );
  const changes = [
    "/repo/new",
    main,
    "/repo/unloaded/new",
    "/elsewhere/file",
  ].map((path) => ({ path, kind: "created" as const }));
  expect(affectedParents(model, changes)).toEqual([root, src]);
  expect(
    affectedParents(newTree("C:\\", [], "\\"), [
      { path: "C:\\new", kind: "created" },
    ]),
  ).toEqual(["C:\\"]);
});
