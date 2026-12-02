import { afterEach, expect, test, vi } from "vitest";
import { HostError } from "../../host/connection";
import type { HostConnection } from "../../host/connection";
import { githubStore, GithubSession } from "./GithubSession";

const dialog = vi.hoisted(() => ({
  answers: [] as string[],
  titles: [] as string[],
  actions: [] as string[][],
  probe: undefined as (() => unknown) | undefined,
  probed: [] as unknown[],
}));
vi.mock("../../design/primitives/Dialog", () => ({
  confirm: (options: { title: string; actions: { label: string }[] }) => {
    dialog.titles.push(options.title);
    dialog.actions.push(options.actions.map(({ label }) => label));
    if (dialog.probe) dialog.probed.push(dialog.probe());
    return Promise.resolve(dialog.answers.shift() ?? "cancel");
  },
}));

type Call = [string, Record<string, unknown>];

function open(
  answer: (method: string, params: Record<string, unknown>) => unknown,
) {
  const calls: Call[] = [];
  const host = {
    kind: "ws",
    call: (method: string, params: Record<string, unknown>) => {
      calls.push([method, params]);
      try {
        return Promise.resolve(answer(method, params));
      } catch (error) {
        return Promise.reject(error);
      }
    },
  } as unknown as HostConnection;
  const session = new GithubSession(
    host,
    "/repo",
    () => "main",
    () => Promise.resolve(),
  );
  return { session, calls };
}

const origin = {
  remotes: [
    {
      name: "origin",
      fetchUrl: "/srv/repo.git",
      pushUrl: "/srv/repo.git",
      defaultBranch: "main",
    },
  ],
};

let current: GithubSession | undefined;
afterEach(() => {
  current?.dispose();
  dialog.titles.length = 0;
  dialog.actions.length = 0;
  dialog.answers.length = 0;
  dialog.probe = undefined;
  dialog.probed.length = 0;
});

test("pushing the default branch needs a second confirmation that names it", async () => {
  const { session, calls } = open((method, params) => {
    if (method === "git.remotes") return origin;
    if (method === "github.status")
      throw new HostError("unavailable", "not under test");
    if (method === "git.push" && params.confirmDefaultBranch !== "main")
      throw new HostError("invalid_params", "default branch", {
        kind: "default_branch_confirm_required",
        defaultBranch: "main",
      });
    return { remote: "origin", branch: "main", sha: "abc" };
  });
  current = session;
  await session.refresh();

  // Nothing runs while either question is open: the panel is not shown as pushing.
  dialog.probe = () => githubStore.getState().busy;
  dialog.answers.push("push", "cancel");
  await session.push("main");
  expect(dialog.probed).toEqual([undefined, undefined]);
  expect(dialog.titles).toEqual([
    "Push main to origin?",
    "main is the default branch of origin",
  ]);
  expect(dialog.actions[1]).toContain("Push to main");
  const pushes = () => calls.filter(([method]) => method === "git.push");
  expect(pushes()).toHaveLength(1);
  expect(pushes()[0][1]).toMatchObject({ confirm: true, branch: "main" });

  dialog.answers.push("push", "push");
  await session.push("main");
  expect(pushes()).toHaveLength(3);
  expect(pushes()[2][1]).toMatchObject({
    confirm: true,
    confirmDefaultBranch: "main",
  });

  dialog.answers.push("cancel");
  await session.push("main");
  expect(pushes()).toHaveLength(3);
});

test("a branch only recorded as the default is named as the former default", async () => {
  const { session } = open((method, params) => {
    if (method === "git.remotes") return origin;
    if (method === "github.status")
      throw new HostError("unavailable", "not under test");
    if (method === "git.push" && params.confirmDefaultBranch !== "master")
      throw new HostError("invalid_params", "default branch", {
        kind: "default_branch_confirm_required",
        defaultBranch: "main",
        recordedDefaultBranch: "master",
      });
    return { remote: "origin", branch: "master", sha: "abc" };
  });
  current = session;
  await session.refresh();
  dialog.answers.push("push", "cancel");
  await session.push("master");
  expect(dialog.titles[1]).toBe("master was the default branch of origin");
});

test("a push URL whose default cannot be checked is named as such", async () => {
  const { session } = open((method, params) => {
    if (method === "git.remotes") return origin;
    if (method === "github.status")
      throw new HostError("unavailable", "not under test");
    if (method === "git.push" && params.confirmDefaultBranch !== "topic")
      throw new HostError("invalid_params", "default branch", {
        kind: "default_branch_confirm_required",
        defaultBranch: "main",
        recordedDefaultBranch: "main",
        pushUrlDiffers: true,
      });
    return { remote: "origin", branch: "topic", sha: "abc" };
  });
  current = session;
  await session.refresh();
  dialog.answers.push("push", "cancel");
  await session.push("topic");
  expect(dialog.titles[1]).toBe(
    "topic may be the default branch where origin pushes",
  );
});

test("a missing GitHub CLI is shown with its fix and nothing is listed", async () => {
  const { session, calls } = open((method) => {
    if (method === "git.remotes") return origin;
    if (method === "github.status")
      return {
        installed: false,
        executable: null,
        version: null,
        authenticated: false,
        accounts: [],
        problem: "The GitHub CLI (gh) was not found.",
        fix: "Install the GitHub CLI",
      };
    throw new Error(`unexpected ${method}`);
  });
  current = session;
  await session.refresh();
  const state = githubStore.getState();
  expect(state.status?.fix).toBe("Install the GitHub CLI");
  expect(state.pulls).toBeUndefined();
  expect(calls.map(([method]) => method)).not.toContain("github.prList");
});

test("the pull request form starts from the branch, the remote's default and a prefill", async () => {
  const { session, calls } = open((method) =>
    method === "git.remotes"
      ? origin
      : method === "github.status"
        ? {
            installed: true,
            executable: "/usr/bin/gh",
            version: "2.89.0",
            authenticated: true,
            accounts: [],
            problem: null,
            fix: null,
          }
        : method === "github.prList"
          ? { pullRequests: [] }
          : { url: "https://github.com/o/r/pull/1" },
  );
  current = session;
  await session.refresh();
  session.openCreate({ head: "viscosity/task", body: "Summary" });
  expect(githubStore.getState().draft).toEqual({
    head: "viscosity/task",
    base: "main",
    title: "",
    body: "Summary",
    draft: false,
  });
  await session.create({
    head: "viscosity/task",
    base: "main",
    title: "T",
    body: "Summary",
    draft: true,
  });
  expect(calls.find(([method]) => method === "github.prCreate")?.[1]).toEqual({
    root: "/repo",
    // The remote the branch is pushed to: its owner qualifies the head.
    remote: "origin",
    head: "viscosity/task",
    base: "main",
    title: "T",
    body: "Summary",
    draft: true,
    confirm: true,
  });
  expect(githubStore.getState().draft).toBeUndefined();
});

test("a push before the remotes were loaded loads them first", async () => {
  const { session, calls } = open((method) => {
    if (method === "git.remotes") return origin;
    if (method === "github.status")
      throw new HostError("unavailable", "not under test");
    return { remote: "origin", branch: "feature", sha: "abc" };
  });
  current = session;
  dialog.answers.push("push");
  await session.push("feature");
  expect(dialog.titles).toEqual(["Push feature to origin?"]);
  expect(calls.find(([method]) => method === "git.push")?.[1]).toMatchObject({
    remote: "origin",
    branch: "feature",
    confirm: true,
  });
});
