import { create } from "zustand";
import { confirm } from "../../design/primitives/Dialog";
import { pick } from "../../design/primitives/QuickPick";
import { HostError } from "../../host/connection";
import type { HostConnection } from "../../host/connection";
import type { GitInfo } from "../../protocol/generated/GitInfo";
import type { GitStatusFile } from "../../protocol/generated/GitStatusFile";
import { registerCommand } from "../../shell/commands";
import { showError } from "../../shell/toasts";
import type { EditorSession } from "../editor/EditorSession";
import { describeTab } from "../editor/tabs";
import {
  changedFileCount,
  decorations,
  gitPath,
  relativeGitPath,
} from "./status";
import {
  allowed,
  isCodeshareGuest,
  missingPermission,
} from "../codeshare/store";
import type { ChangeRow, GitDecoration } from "./status";

interface State {
  info?: GitInfo;
  files: GitStatusFile[];
  count: number;
  decorations: Map<string, GitDecoration>;
  message: string;
  error?: string;
  busy: boolean;
  revision: number;
}

const initial: State = {
  info: undefined,
  files: [],
  count: 0,
  decorations: new Map(),
  message: "",
  error: undefined,
  busy: false,
  revision: 0,
};
export const gitStore = create<State>(() => initial);

const cancel = { id: "cancel", label: "Cancel" };
const okay = { id: "ok", label: "OK", variant: "primary" } as const;

export function commitReason(state: State) {
  if (!state.info?.identityConfigured)
    return "Git user.name and user.email are not configured";
  if (state.files.some(({ conflicted }) => conflicted))
    return "Resolve merge conflicts before committing";
  if (
    !state.files.some(({ index, conflicted }) => index !== "." && !conflicted)
  )
    return "Nothing staged";
  if (!state.message.trim()) return "Enter a commit message";
  return undefined;
}

export class GitSession {
  private alive = true;
  private requested = 0;
  private timer: number | undefined;
  private stops: (() => void)[];
  private branchPrompt?: (
    submit: (name: string) => Promise<void>,
  ) => Promise<void>;
  readonly root: string;

  constructor(
    readonly host: HostConnection,
    readonly editor: EditorSession,
  ) {
    this.root = editor.workspace.rootPath;
    gitStore.setState(initial);
    window.addEventListener("focus", this.focus);
    this.stops = [
      registerCommand({
        id: "git.refresh",
        title: "Refresh Source Control",
        category: "Git",
        run: () => this.refresh(),
      }),
      registerCommand({
        id: "git.commit",
        title: "Commit",
        category: "Git",
        when: () =>
          allowed("git") &&
          !gitStore.getState().busy &&
          !commitReason(gitStore.getState()),
        run: () => this.commit().catch(showError),
      }),
      registerCommand({
        id: "git.stageAll",
        title: "Stage All",
        category: "Git",
        when: () =>
          allowed("git") &&
          this.stageable().length > 0 &&
          !gitStore.getState().busy,
        run: () => this.change("stage", this.stageable()).catch(showError),
      }),
      registerCommand({
        id: "git.unstageAll",
        title: "Unstage All",
        category: "Git",
        when: () =>
          allowed("git") &&
          this.staged().length > 0 &&
          !gitStore.getState().busy,
        run: () => this.change("unstage", this.staged()).catch(showError),
      }),
      registerCommand({
        id: "git.checkout",
        title: "Switch Git Branch",
        category: "Git",
        // Codeshare guests cannot switch the host's branch.
        when: () => !isCodeshareGuest() && !!gitStore.getState().info?.isRepo,
        run: () => this.checkout().catch(showError),
      }),
      registerCommand({
        id: "git.openChanges",
        title: "Open Changes",
        category: "Git",
        when: () => !!this.activeFile(),
        run: () => {
          const file = this.activeFile();
          if (file)
            this.editor.openGitDiff(
              gitPath(this.top, file.path),
              file.worktree === "." && !file.untracked,
            );
        },
      }),
      registerCommand({
        id: "git.history",
        title: "Show Git History",
        category: "Git",
        when: () => !!gitStore.getState().info?.isRepo,
        run: () => this.editor.openGitHistory(),
      }),
      registerCommand({
        id: "git.fileHistory",
        title: "Show Git History of Active File",
        category: "Git",
        when: () => !!this.activeRelative(),
        run: () => {
          const path = this.activeRelative();
          if (path) this.editor.openGitHistory(path);
        },
      }),
    ];
    void this.refresh();
  }

  /** The active editor file, relative to the repository, when it is a workspace file. */
  private activeRelative() {
    if (!gitStore.getState().info?.isRepo || !this.editor.activePath) return;
    const tab = describeTab(this.editor.activePath);
    return tab.kind === "text"
      ? relativeGitPath(this.top, tab.path)
      : undefined;
  }

  get top() {
    return gitStore.getState().info?.topLevel ?? this.root;
  }

  private activeFile() {
    if (!this.editor.activePath) return;
    const path = relativeGitPath(
      this.top,
      describeTab(this.editor.activePath).path,
    );
    return gitStore.getState().files.find((file) => file.path === path);
  }

  private staged() {
    return gitStore
      .getState()
      .files.filter(({ index, conflicted }) => index !== "." && !conflicted);
  }

  private stageable() {
    return gitStore
      .getState()
      .files.filter(
        ({ worktree, conflicted }) => worktree !== "." && !conflicted,
      );
  }

  private focus = () => {
    void this.refresh();
  };

  diskChanged() {
    clearTimeout(this.timer);
    this.timer = window.setTimeout(() => void this.refresh(), 400);
  }

  async refresh() {
    clearTimeout(this.timer);
    const request = ++this.requested;
    try {
      const info = await this.host.call("git.info", { root: this.root });
      const { files } = info.isRepo
        ? await this.host.call("git.status", { root: this.root })
        : { files: [] };
      if (this.alive && this.requested === request)
        gitStore.setState(({ revision }) => ({
          info,
          files,
          count: changedFileCount(files),
          revision: revision + 1,
          error: undefined,
          decorations: decorations(info.topLevel ?? this.root, files),
        }));
    } catch (error) {
      if (this.alive && this.requested === request)
        gitStore.setState({ error: HostError.from(error).message });
    }
  }

  open(row: ChangeRow) {
    this.editor.openGitDiff(
      gitPath(this.top, row.file.path),
      row.section === "staged",
    );
  }

  openFile(row: ChangeRow) {
    this.editor.open(gitPath(this.top, row.file.path));
  }

  forwardBranchPrompt(prompt: GitSession["branchPrompt"]) {
    this.branchPrompt = prompt;
    return () => {
      this.branchPrompt = undefined;
    };
  }

  private async checkout() {
    const { current, branches } = await this.host.call("git.branches", {
      root: this.root,
    });
    const create = Symbol("create branch");
    const choice = await pick<string | symbol>({
      placeholder: "Switch Git Branch",
      items: [
        ...branches.map((branch) => ({
          id: branch.name,
          label: branch.name,
          hint: branch.isCurrent ? "Current" : undefined,
          value: branch.name,
        })),
        { id: "", label: "Create new branch…", value: create },
      ],
    });
    if (choice === undefined || choice === current || !this.alive) return;
    if (choice === create) {
      await this.branchPrompt?.((branch) =>
        this.mutate(() =>
          this.host.call("git.checkout", {
            root: this.root,
            branch,
            create: true,
          }),
        ),
      );
    } else if (typeof choice === "string") {
      try {
        await this.mutate(() =>
          this.host.call("git.checkout", { root: this.root, branch: choice }),
        );
      } catch (error) {
        await confirm({
          title: "Could not switch branches",
          body: HostError.from(error).message,
          cancelId: "ok",
          actions: [okay],
        });
      }
    }
  }

  async change(
    action: "stage" | "unstage" | "discard",
    files: readonly GitStatusFile[],
  ) {
    if (files.length === 0 || !this.alive) return;
    if (isCodeshareGuest() && (action === "discard" || !allowed("git")))
      throw new HostError(
        "permission_denied",
        action === "discard"
          ? "Discarding changes is not available to Codeshare guests"
          : missingPermission("git"),
      );
    if (action === "discard") {
      const file = files[0];
      const noun =
        files.length === 1 ? `“${file.path}”` : `${files.length} files`;
      const trash = files.some(({ untracked }) => untracked);
      const answer = await confirm({
        title: `Discard changes to ${noun}?`,
        body: trash
          ? files.every(({ untracked }) => untracked)
            ? "The untracked files will be moved to the trash."
            : "Tracked files will be restored from the index. Untracked files will be moved to the trash."
          : "The working tree will be restored from the index.",
        cancelId: "cancel",
        actions: [
          { id: "discard", label: "Discard Changes", variant: "primary" },
          cancel,
        ],
      });
      if (answer !== "discard") return;
    }
    const paths = Array.from(
      new Set(
        files.flatMap(({ path, origPath }) =>
          origPath && action !== "discard" ? [origPath, path] : [path],
        ),
      ),
    );
    await this.mutate(() =>
      action === "discard"
        ? // The user confirmed above; the host refuses a discard without it.
          this.host.call("git.discard", {
            root: this.root,
            paths,
            confirm: true,
          })
        : this.host.call(`git.${action}`, { root: this.root, paths }),
    );
  }

  async commit() {
    const state = gitStore.getState();
    if (commitReason(state) || state.busy) return;
    await this.mutate(async () => {
      await this.host.call("git.commit", {
        root: this.root,
        message: state.message,
      });
      if (this.alive && gitStore.getState().message === state.message)
        gitStore.setState({ message: "" });
    });
  }

  private async mutate<T>(operation: () => Promise<T>) {
    if (!this.alive) return;
    if (gitStore.getState().busy)
      throw new Error("A Git operation is already running");
    gitStore.setState({ busy: true });
    try {
      await operation();
    } finally {
      if (this.alive) {
        await this.refresh();
        gitStore.setState({ busy: false });
      }
    }
  }

  dispose() {
    this.alive = false;
    window.removeEventListener("focus", this.focus);
    clearTimeout(this.timer);
    this.stops.forEach((stop) => stop());
    gitStore.setState(initial);
  }
}
