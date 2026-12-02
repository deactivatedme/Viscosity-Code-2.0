// @vitest-environment jsdom
import { act, cleanup, render, screen } from "@testing-library/react";
import { afterEach, expect, test, vi } from "vitest";
import type { Mission } from "../../protocol/generated/Mission";
import type { GithubStatus } from "../../protocol/generated/GithubStatus";
import { githubStore } from "../github/GithubSession";
import type { GithubSession } from "../github/GithubSession";
import { MissionPublish } from "./MissionPublish";

afterEach(() => {
  cleanup();
  githubStore.setState({ checks: {} }, true);
});

const signedIn: GithubStatus = {
  installed: true,
  executable: "/usr/bin/gh",
  version: "2.89.0",
  authenticated: true,
  accounts: [],
  problem: null,
  fix: null,
};

test("asks gh itself when Source Control has not loaded the state", async () => {
  const refresh = vi.fn(() => {
    githubStore.setState({ status: signedIn });
    return Promise.resolve();
  });
  const session = { refresh } as unknown as GithubSession;
  githubStore.setState({ session, checks: {} }, true);
  const mission = {
    id: "m1",
    integrationBranch: "viscosity/m1",
    baseRef: "main",
    title: "M",
    goal: "G",
  } as unknown as Mission;
  await act(async () => {
    render(<MissionPublish mission={mission} tasks={[]} />);
    await Promise.resolve();
  });
  expect(refresh).toHaveBeenCalledTimes(1);
  const open = screen.getByRole<HTMLButtonElement>("button", {
    name: "Open Pull Request…",
  });
  expect(open.disabled).toBe(false);
  expect(open.title).toBe("Create a pull request from viscosity/m1");
});

test("an unknown sign-in state is Unavailable, not signed out", () => {
  const session = {
    refresh: () => new Promise<void>(() => undefined),
  } as unknown as GithubSession;
  githubStore.setState({ session, checks: {} }, true);
  const mission = {
    id: "m2",
    integrationBranch: "viscosity/m2",
    baseRef: "main",
    title: "M",
    goal: "G",
  } as unknown as Mission;
  render(<MissionPublish mission={mission} tasks={[]} />);
  expect(screen.getByRole("button", { name: "Open Pull Request…" }).title).toBe(
    "GitHub CLI state: Unavailable",
  );
});
