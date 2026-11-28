import { expect, test } from "vitest";
import type { GitInfo } from "../../protocol/generated/GitInfo";
import type { GitStatusFile } from "../../protocol/generated/GitStatusFile";
import {
  branchText,
  changedFileCount,
  decorations,
  groupChanges,
  gitPath,
  relativeGitPath,
} from "./status";

function change(path: string, fields: Partial<GitStatusFile>) {
  return {
    path,
    origPath: null,
    index: ".",
    worktree: ".",
    conflicted: false,
    untracked: false,
    ...fields,
  };
}

test("counts files once while grouping both deltas of a partly staged file", () => {
  const files = [
    change("src/deep/a.txt", { index: "M", worktree: "M" }),
    change("src/new.txt", { worktree: "?", untracked: true }),
    change("test.txt", { index: "U", worktree: "U", conflicted: true }),
    change("docs/removed.txt", { worktree: "D" }),
  ];
  expect(
    changedFileCount([
      ...files,
      change("src/deep/a.txt", { worktree: "?", untracked: true }),
    ]),
  ).toBe(4);
  const groups = groupChanges(files);
  expect(Object.values(groups).map((rows) => rows.length)).toEqual([
    1, 1, 2, 1,
  ]);
  const tree = decorations("/project", files);
  expect(tree.get("/project/src")).toMatchObject({ folder: true });
  expect(tree.get("/project/src/deep")).toMatchObject({ folder: true });
  expect(tree.get("/project/docs")).toMatchObject({ folder: true });
  expect(tree.has("/project/docs/removed.txt")).toBe(false);
  expect(tree.get("/project/test.txt")).toEqual({ letter: "U" });
  const win = gitPath("C:\\Project", "src/a.txt");
  expect(relativeGitPath("c:\\project", win)).toBe("src/a.txt");
});

test("branch status shows upstream counts only when they matter", () => {
  const info: GitInfo = {
    isRepo: true,
    gitVersion: "2.43.0",
    topLevel: "/repo",
    branch: "main",
    detachedHead: null,
    upstream: "origin/main",
    ahead: 2,
    behind: 1,
    hasCommits: true,
    identityConfigured: true,
  };
  expect(branchText(info, 3)).toBe("⎇ main ↑2 ↓1 *");
  expect(branchText({ ...info, upstream: null }, 0)).toBe("⎇ main");
  expect(
    branchText(
      { ...info, branch: null, detachedHead: "abc1234", upstream: null },
      0,
    ),
  ).toBe("⎇ abc1234 (detached)");
});
