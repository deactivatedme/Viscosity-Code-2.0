import { CheckpointsList } from "../checkpoints/Checkpoints";
import type { EditorSession } from "../editor/EditorSession";
import {
  Check,
  FileText,
  History,
  Minus,
  Plus,
  RefreshCw,
  RotateCcw,
} from "lucide-react";
import { useEffect, useRef } from "react";
import { Button, IconButton } from "../../design/primitives/controls";
import { showMenu } from "../../design/primitives/Menu";
import { registerCommand, runCommand } from "../../shell/commands";
import { isMac } from "../../shell/keybindings";
import { showError } from "../../shell/toasts";
import { branchText, groupChanges } from "./status";
import type { ChangeRow, GitSection } from "./status";
import { commitReason, gitStore } from "./GitSession";
import type { GitSession } from "./GitSession";
import {
  codeshareStore,
  missingPermission,
  useAllowed,
} from "../codeshare/store";
import { GithubPanel } from "../github/GithubPanel";
import { githubStore } from "../github/GithubSession";
import styles from "./git.module.css";

const sectionNames = {
  conflicts: "Merge Conflicts",
  staged: "Staged Changes",
  changes: "Changes",
  untracked: "Untracked",
};

export function runGitCommand(id: string) {
  return Promise.resolve(runCommand(id)).catch(showError);
}

export function GitBranchStatus() {
  const info = gitStore((state) => state.info);
  const count = gitStore((state) => state.count);
  if (!info?.isRepo) return null;
  return (
    <button
      type="button"
      className={styles.branch}
      title="Switch Git Branch"
      onClick={() => void runGitCommand("git.checkout")}
    >
      {branchText(info, count)}
    </button>
  );
}

export function GitView({
  session,
  editor,
}: {
  session: GitSession;
  editor?: EditorSession;
}) {
  const guest = codeshareStore((state) => state.controller?.guest === true);
  const state = gitStore();
  const github = githubStore((store) => store.session);
  const groups = groupChanges(state.files);
  const rows = useRef<HTMLDivElement>(null);
  const active = useRef<ChangeRow | undefined>(undefined);
  const sections = Object.keys(sectionNames) as GitSection[];

  useEffect(() => {
    const register = (
      id: string,
      title: string,
      run: () => void | Promise<void>,
      when?: () => boolean,
    ) =>
      registerCommand({
        id: `git.row.${id}`,
        category: "Git",
        hidden: true,
        title,
        run,
        when,
      });
    const single = (
      action: "stage" | "unstage" | "discard",
      fallback?: (row: ChangeRow) => boolean,
    ) => ({
      when: () =>
        !!active.current &&
        !gitStore.getState().busy &&
        (!fallback || fallback(active.current)),
      run: () =>
        active.current && session.change(action, [active.current.file]),
    });
    const stage = single("stage", (row) => row.section !== "staged");
    const unstage = single("unstage", (row) => row.section === "staged");
    const discard = single(
      "discard",
      (row) => row.section === "changes" || row.section === "untracked",
    );
    const stops = [
      register("diff", "Open Changes", () => {
        if (active.current) session.open(active.current);
      }),
      register(
        "open",
        "Open File",
        () => {
          if (active.current) session.openFile(active.current);
        },
        () => !!active.current && active.current.letter !== "D",
      ),
      register("stage", "Stage", stage.run, stage.when),
      register("unstage", "Unstage", unstage.run, unstage.when),
      register("discard", "Discard Changes", discard.run, discard.when),
      ...(["changes", "untracked"] as const).flatMap((section) =>
        (["stage", "discard"] as const).map((action) =>
          register(
            `${action}.${section}`,
            action === "stage" ? "Stage All" : "Discard All",
            () =>
              session.change(
                action,
                groupChanges(gitStore.getState().files)[section].map(
                  ({ file }) => file,
                ),
              ),
            () =>
              !gitStore.getState().busy &&
              groupChanges(gitStore.getState().files)[section].length > 0,
          ),
        ),
      ),
    ];
    return () => stops.forEach((stop) => stop());
  }, [session]);

  function apply(row: ChangeRow, name: string) {
    active.current = row;
    void runGitCommand(`git.row.${name}`);
  }

  const canCommit = useAllowed("git");
  const reason = canCommit ? commitReason(state) : missingPermission("git");
  return (
    <section aria-label="Source Control view" className={styles.view}>
      <header className={styles.header}>
        <h2>Source Control</h2>
        <IconButton
          size="sm"
          label="Show Git History"
          disabled={!state.info?.isRepo}
          onClick={() => void runGitCommand("git.history")}
        >
          <History size={14} />
        </IconButton>
        <IconButton
          size="sm"
          label="Refresh Source Control"
          onClick={() => void runGitCommand("git.refresh")}
        >
          <RefreshCw size={14} />
        </IconButton>
      </header>
      {state.error ? (
        <p className={styles.note} role="alert">
          {state.error}
        </p>
      ) : state.info && !state.info.isRepo ? (
        <p className={styles.note}>This folder is not a Git repository.</p>
      ) : (
        state.info?.isRepo && (
          <>
            <form
              className={styles.commit}
              onSubmit={(event) => {
                event.preventDefault();
                void runGitCommand("git.commit");
              }}
            >
              <textarea
                rows={1}
                aria-label="Commit message"
                placeholder="Commit message"
                value={state.message}
                onChange={(event) =>
                  gitStore.setState({ message: event.target.value })
                }
                onKeyDown={(event) => {
                  if (
                    event.key === "Enter" &&
                    (isMac() ? event.metaKey : event.ctrlKey)
                  ) {
                    event.preventDefault();
                    void runGitCommand("git.commit");
                  }
                }}
              />
              <Button
                type="submit"
                size="sm"
                variant="primary"
                disabled={!!reason || state.busy}
                title={state.busy ? "Git operation in progress" : reason}
              >
                <Check size={14} /> Commit
              </Button>
              {reason && (
                <div className={styles.reason}>
                  <p>{reason}</p>
                  {!state.info.identityConfigured && (
                    <pre>
                      {
                        'git config user.name "Your Name"\ngit config user.email "you@example.com"'
                      }
                    </pre>
                  )}
                </div>
              )}
            </form>
            <div className={styles.rows} ref={rows}>
              {sections.map((section) => {
                const files = groups[section];
                if (files.length === 0) return null;
                const title = sectionNames[section];
                return (
                  <section
                    aria-label={title}
                    className={styles.section}
                    key={section}
                  >
                    <header className={styles.sectionHeader}>
                      <h3>
                        {title} <span>{files.length}</span>
                      </h3>
                      {section === "staged" && (
                        <IconButton
                          size="sm"
                          label="Unstage All"
                          disabled={state.busy}
                          onClick={() => void runGitCommand("git.unstageAll")}
                        >
                          <Minus size={13} />
                        </IconButton>
                      )}
                      {(section === "changes" || section === "untracked") && (
                        <>
                          <IconButton
                            size="sm"
                            label="Stage All"
                            disabled={state.busy}
                            onClick={() =>
                              void runGitCommand(`git.row.stage.${section}`)
                            }
                          >
                            <Plus size={13} />
                          </IconButton>
                          <IconButton
                            size="sm"
                            label="Discard All"
                            disabled={state.busy}
                            onClick={() =>
                              void runGitCommand(`git.row.discard.${section}`)
                            }
                          >
                            <RotateCcw size={13} />
                          </IconButton>
                        </>
                      )}
                    </header>
                    {files.map((row) => {
                      const { file, letter } = row;
                      const last = file.path.lastIndexOf("/");
                      const mode = section === "staged" ? "unstage" : "stage";
                      const canDiscard =
                        section === "changes" || section === "untracked";
                      return (
                        <div
                          className={styles.row}
                          key={file.path}
                          onContextMenu={(event) => {
                            event.preventDefault();
                            active.current = row;
                            showMenu({ x: event.clientX, y: event.clientY }, [
                              { command: "git.row.diff" },
                              { command: "git.row.open" },
                              { command: `git.row.${mode}` },
                              { command: "git.row.discard" },
                            ]);
                          }}
                        >
                          <button
                            type="button"
                            className={styles.file}
                            data-git-row=""
                            title={
                              file.origPath
                                ? `${file.origPath} → ${file.path}`
                                : file.path
                            }
                            onClick={() => apply(row, "diff")}
                            onKeyDown={(event) => {
                              if (event.key === " ") {
                                event.preventDefault();
                                apply(row, mode);
                              } else if (
                                event.key === "ArrowUp" ||
                                event.key === "ArrowDown"
                              ) {
                                event.preventDefault();
                                const buttons = Array.from(
                                  rows.current?.querySelectorAll<HTMLButtonElement>(
                                    "[data-git-row]",
                                  ) ?? [],
                                );
                                buttons[
                                  buttons.indexOf(event.currentTarget) +
                                    (event.key === "ArrowUp" ? -1 : 1)
                                ]?.focus();
                              }
                            }}
                          >
                            <span className={styles.name}>
                              {file.path.slice(last + 1)}
                            </span>
                            {last !== -1 && (
                              <span className={styles.directory}>
                                {file.path.slice(0, last)}
                              </span>
                            )}
                          </button>
                          <div className={styles.actions}>
                            <IconButton
                              size="sm"
                              label="Open File"
                              disabled={letter === "D"}
                              onClick={() => apply(row, "open")}
                            >
                              <FileText size={12} />
                            </IconButton>
                            <IconButton
                              size="sm"
                              label={mode === "stage" ? "Stage" : "Unstage"}
                              disabled={state.busy}
                              onClick={() => apply(row, mode)}
                            >
                              {mode === "stage" ? (
                                <Plus size={12} />
                              ) : (
                                <Minus size={12} />
                              )}
                            </IconButton>
                            {canDiscard && (
                              <IconButton
                                size="sm"
                                label="Discard Changes"
                                disabled={state.busy}
                                onClick={() => apply(row, "discard")}
                              >
                                <RotateCcw size={12} />
                              </IconButton>
                            )}
                          </div>
                          <span
                            className={styles.letter}
                            data-git-letter={letter}
                            aria-label={`Git status ${letter}`}
                          >
                            {letter}
                          </span>
                        </div>
                      );
                    })}
                  </section>
                );
              })}
              {!state.files.length && (
                <p className={styles.note}>No changes.</p>
              )}
            </div>
          </>
        )
      )}
      {github && !guest && state.info?.isRepo && (
        <GithubPanel session={github} branch={state.info.branch ?? undefined} />
      )}
      {editor && !guest && <CheckpointsList session={editor} />}
    </section>
  );
}
