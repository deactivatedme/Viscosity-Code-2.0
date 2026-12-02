import { create } from "zustand";
import { confirm } from "../../design/primitives/Dialog";
import { HostError } from "../../host/connection";
import type { HostConnection } from "../../host/connection";
import type { GitRemote } from "../../protocol/generated/GitRemote";
import type { GithubCheck } from "../../protocol/generated/GithubCheck";
import type { GithubPullRequest } from "../../protocol/generated/GithubPullRequest";
import type { GithubStatus } from "../../protocol/generated/GithubStatus";
import { registerCommand } from "../../shell/commands";
import { showError, showToast } from "../../shell/toasts";
import { isCodeshareGuest } from "../codeshare/store";
import { openWebUrl } from "../editor/openWebUrl";

export interface PullRequestDraft {
  head: string;
  base: string;
  title: string;
  body: string;
  draft: boolean;
}

interface State {
  session?: GithubSession;
  remotes?: GitRemote[];
  remote?: string;
  remotesError?: string;
  status?: GithubStatus;
  statusError?: string;
  /** Pull requests whose head is the current branch; undefined until gh answered. */
  pulls?: GithubPullRequest[];
  pullsError?: string;
  /** Checks per pull request number, or the error gh gave. */
  checks: Record<number, GithubCheck[] | string>;
  busy?: "fetch" | "push" | "create";
  draft?: PullRequestDraft;
}

export const githubStore = create<State>(() => ({ checks: {} }));

const cancel = { id: "cancel", label: "Cancel" };

function detail(error: unknown, name: string): unknown {
  const details = HostError.from(error).details;
  return details && typeof details === "object"
    ? (details as Record<string, unknown>)[name]
    : undefined;
}
const kind = (error: unknown) => detail(error, "kind");

/** The remote to use: the one picked, else origin, else the only one. */
export function chosenRemote(state: Pick<State, "remotes" | "remote">) {
  const remotes = state.remotes ?? [];
  return (
    remotes.find(({ name }) => name === state.remote) ??
    remotes.find(({ name }) => name === "origin") ??
    remotes[0]
  );
}

/**
 * Remotes, fetch and push through the user's git, and pull requests through the user's
 * signed-in GitHub CLI. Nothing is pushed or created without the user's confirmation.
 */
export class GithubSession {
  private alive = true;
  private requested = 0;
  private stops: (() => void)[];

  constructor(
    readonly host: HostConnection,
    readonly root: string,
    private readonly branch: () => string | undefined,
    private readonly refreshGit: () => Promise<void>,
  ) {
    githubStore.setState({ session: this, checks: {} }, true);
    const owner = () => !isCodeshareGuest();
    this.stops = [
      registerCommand({
        id: "github.refresh",
        title: "Refresh Remote and Pull Requests",
        category: "GitHub",
        when: owner,
        run: () => this.refresh(),
      }),
      registerCommand({
        id: "git.fetch",
        title: "Fetch from Remote",
        category: "Git",
        when: () => owner() && !githubStore.getState().busy && !!this.remote(),
        run: () => this.fetch().catch(showError),
      }),
      registerCommand({
        id: "git.push",
        title: "Push Current Branch…",
        category: "Git",
        when: () =>
          owner() &&
          !githubStore.getState().busy &&
          !!this.remote() &&
          !!this.branch(),
        run: () => {
          const branch = this.branch();
          if (branch) return this.push(branch).catch(showError);
        },
      }),
      registerCommand({
        id: "github.createPullRequest",
        title: "Create Pull Request…",
        category: "GitHub",
        when: () =>
          owner() &&
          !!githubStore.getState().status?.authenticated &&
          !!this.branch(),
        run: () => this.openCreate({}),
      }),
    ];
  }

  private remote() {
    return chosenRemote(githubStore.getState());
  }

  private set(state: Partial<State>) {
    if (this.alive) githubStore.setState(state);
  }

  async refresh() {
    const request = ++this.requested;
    const current = () => this.alive && this.requested === request;
    const remotes = this.host
      .call("git.remotes", { root: this.root })
      .then(({ remotes }) => {
        if (current()) this.set({ remotes, remotesError: undefined });
      })
      .catch((error: unknown) => {
        if (current())
          this.set({ remotesError: HostError.from(error).message });
      });
    try {
      const status = await this.host.call("github.status", {
        root: this.root,
      });
      if (!current()) return;
      this.set({ status, statusError: undefined });
      if (status.authenticated) await this.loadPulls(current);
      else this.set({ pulls: undefined, pullsError: undefined });
    } catch (error) {
      if (current())
        this.set({
          status: undefined,
          statusError: HostError.from(error).message,
        });
    }
    await remotes;
  }

  private async loadPulls(current: () => boolean) {
    const head = this.branch();
    if (!head) {
      this.set({ pulls: [], pullsError: undefined });
      return;
    }
    try {
      const { pullRequests } = await this.host.call("github.prList", {
        root: this.root,
        head,
        state: "all",
        remote: this.remote()?.name,
      });
      if (current()) this.set({ pulls: pullRequests, pullsError: undefined });
    } catch (error) {
      if (current())
        this.set({
          pulls: undefined,
          pullsError: HostError.from(error).message,
        });
    }
  }

  private async busy<T>(what: State["busy"], operation: () => Promise<T>) {
    if (githubStore.getState().busy)
      throw new Error("A remote operation is already running");
    this.set({ busy: what });
    try {
      return await operation();
    } finally {
      this.set({ busy: undefined });
    }
  }

  async fetch() {
    const remote = this.remote();
    if (!remote) return;
    await this.busy("fetch", () =>
      this.host.call("git.fetch", { root: this.root, remote: remote.name }),
    );
    showToast(`Fetched from ${remote.name}`);
    await this.refreshGit();
  }

  /** Asks, then pushes `branch` to the branch of the same name; never forced. */
  async push(branch: string) {
    // Mission buttons can push before Source Control has loaded the remotes.
    if (!githubStore.getState().remotes) await this.refresh();
    const remote = this.remote();
    if (!remote) throw new Error("This repository has no remote to push to");
    const answer = await confirm({
      title: `Push ${branch} to ${remote.name}?`,
      body: `This publishes the commits of ${branch} to ${remote.name}. This app never force-pushes: if the remote has commits this branch does not have, the push is refused.`,
      cancelId: "cancel",
      actions: [{ id: "push", label: "Push", variant: "primary" }, cancel],
    });
    if (answer !== "push") return;
    const params = { root: this.root, remote: remote.name, branch };
    // The user confirmed above; the host refuses a push without it.
    const refused = await this.busy("push", async () => {
      try {
        await this.host.call("git.push", { ...params, confirm: true });
        return undefined;
      } catch (error) {
        if (kind(error) !== "default_branch_confirm_required") throw error;
        // The live default, the locally recorded one (a rename leaves it behind), or none yet.
        if (detail(error, "defaultBranch") === branch) return "live" as const;
        if (detail(error, "recordedDefaultBranch") === branch)
          return "recorded" as const;
        if (detail(error, "pushUrlDiffers") === true)
          return "unchecked" as const;
        return "none" as const;
      }
    });
    if (refused) {
      // Nothing runs while the second question waits, so the panel is not busy.
      const again = await confirm({
        title: {
          live: `${branch} is the default branch of ${remote.name}`,
          recorded: `${branch} was the default branch of ${remote.name}`,
          unchecked: `${branch} may be the default branch where ${remote.name} pushes`,
          none: `${remote.name} has no default branch yet`,
        }[refused],
        body: {
          live: `Others build on ${branch}. Pushing updates it for everyone who uses ${remote.name}. Usually a separate branch and a pull request are the way to change it.`,
          recorded: `${remote.name} last reported ${branch} as its default branch, and others may still build on it. Usually a separate branch and a pull request are the way to change it.`,
          unchecked: `${remote.name} pushes to a different URL than it fetches from, so its default branch there cannot be checked. Others may build on ${branch}.`,
          none: `The first branch pushed to ${remote.name} usually becomes its default branch, which others build on.`,
        }[refused],
        cancelId: "cancel",
        actions: [
          { id: "push", label: `Push to ${branch}`, variant: "primary" },
          cancel,
        ],
      });
      if (again !== "push") return;
      await this.busy("push", () =>
        this.host.call("git.push", {
          ...params,
          confirm: true,
          confirmDefaultBranch: branch,
        }),
      );
    }
    showToast(`Pushed ${branch} to ${remote.name}`);
    await this.refreshGit();
    await this.refresh();
  }

  /** Opens the pull request form; `body` can be prefilled from a mission or handoff. */
  openCreate(prefill: Partial<PullRequestDraft>) {
    const head = prefill.head ?? this.branch() ?? "";
    this.set({
      draft: {
        head,
        base: prefill.base ?? this.remote()?.defaultBranch ?? "",
        title: prefill.title ?? "",
        body: prefill.body ?? "",
        draft: prefill.draft ?? false,
      },
    });
  }

  closeCreate() {
    this.set({ draft: undefined });
  }

  /** Called from the form, whose submit button is the user's confirmation. */
  async create(draft: PullRequestDraft) {
    const { url } = await this.busy("create", () =>
      this.host.call("github.prCreate", {
        root: this.root,
        ...draft,
        remote: this.remote()?.name,
        confirm: true,
      }),
    );
    this.closeCreate();
    showToast(`Pull request created: ${url}`);
    await this.refresh();
  }

  async checks(number: number) {
    try {
      const { checks } = await this.host.call("github.prChecks", {
        root: this.root,
        number,
      });
      this.set({
        checks: { ...githubStore.getState().checks, [number]: checks },
      });
    } catch (error) {
      this.set({
        checks: {
          ...githubStore.getState().checks,
          [number]: HostError.from(error).message,
        },
      });
    }
  }

  /** An issue's title and body through gh, for a prefilled prompt. */
  issue(reference: string) {
    return this.host.call("github.issue", { root: this.root, reference });
  }

  open(url: string) {
    return openWebUrl(this.host, url);
  }

  dispose() {
    this.alive = false;
    this.stops.forEach((stop) => stop());
    githubStore.setState({ checks: {} }, true);
  }
}
