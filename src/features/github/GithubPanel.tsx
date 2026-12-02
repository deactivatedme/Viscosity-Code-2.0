import { useCallback, useEffect, useState } from "react";
import {
  Download,
  ExternalLink,
  GitPullRequest,
  RefreshCw,
  Upload,
} from "lucide-react";
import { IconButton } from "../../design/primitives/controls";
import { Select } from "../../design/primitives/settingsControls";
import type { GithubPullRequest } from "../../protocol/generated/GithubPullRequest";
import { runCommand } from "../../shell/commands";
import { showError } from "../../shell/toasts";
import { useAction } from "../../shell/useAction";
import { chosenRemote, githubStore } from "./GithubSession";
import type { GithubSession } from "./GithubSession";
import git from "../git/git.module.css";
import styles from "./github.module.css";

const run = (id: string) => () =>
  void Promise.resolve(runCommand(id)).catch(showError);

/** "Checks" names what gh's bucket means; anything else is shown as GitHub reports it. */
const buckets: Record<string, string> = {
  pass: "Passed",
  fail: "Failed",
  pending: "Pending",
  skipping: "Skipped",
  cancel: "Cancelled",
};

function PullRequestRow({
  session,
  pull,
}: {
  session: GithubSession;
  pull: GithubPullRequest;
}) {
  const checks = githubStore((state) => state.checks[pull.number]);
  const [shown, setShown] = useState(false);
  const toggle = useAction(
    `github.pr.${pull.number}.checks`,
    `Show Checks of Pull Request #${pull.number}`,
    "GitHub",
    useCallback(async () => {
      setShown((open) => !open);
      await session.checks(pull.number);
    }, [session, pull.number]),
  );
  const open = useAction(
    `github.pr.${pull.number}.open`,
    `Open Pull Request #${pull.number} on GitHub`,
    "GitHub",
    useCallback(() => session.open(pull.url), [session, pull.url]),
  );
  return (
    <li className={styles.pull}>
      <div className={git.row}>
        <button
          type="button"
          className={styles.pullTitle}
          aria-expanded={shown}
          title={`${pull.headRefName} → ${pull.baseRefName}`}
          onClick={toggle}
        >
          <span>
            #{pull.number} {pull.title}
          </span>
          <small>
            {pull.isDraft ? "Draft · " : ""}
            {pull.state.toLowerCase()} · into {pull.baseRefName}
            {pull.author ? ` · ${pull.author}` : ""}
          </small>
        </button>
        <IconButton size="sm" label="Open on GitHub" onClick={open}>
          <ExternalLink size={12} />
        </IconButton>
      </div>
      {shown &&
        (checks === undefined ? null : typeof checks === "string" ? (
          <p className={git.note} role="alert">
            {checks}
          </p>
        ) : checks.length === 0 ? (
          <p className={git.note}>GitHub reports no checks.</p>
        ) : (
          <ul
            className={styles.checks}
            aria-label={`Checks of #${pull.number}`}
          >
            {checks.map((check) => (
              <li key={`${check.workflow ?? ""}/${check.name}`}>
                <span data-bucket={check.bucket}>
                  {buckets[check.bucket] ?? check.state}
                </span>
                {check.workflow ? `${check.workflow} / ` : ""}
                {check.name}
              </li>
            ))}
          </ul>
        ))}
    </li>
  );
}

/** Remote, fetch, push and the current branch's pull requests (Source Control view). */
export function GithubPanel({
  session,
  branch,
}: {
  session: GithubSession;
  branch?: string;
}) {
  const state = githubStore();
  const remote = chosenRemote(state);
  useEffect(() => {
    void session.refresh();
  }, [session, branch]);
  const { status } = state;
  return (
    <section aria-label="Remote and pull requests" className={styles.panel}>
      <header className={git.sectionHeader}>
        <h3>Remote</h3>
        <IconButton
          size="sm"
          label="Fetch from Remote"
          disabled={!remote || !!state.busy}
          onClick={run("git.fetch")}
        >
          <Download size={13} />
        </IconButton>
        <IconButton
          size="sm"
          label="Push Current Branch"
          disabled={!remote || !branch || !!state.busy}
          onClick={run("git.push")}
        >
          <Upload size={13} />
        </IconButton>
      </header>
      {state.remotesError ? (
        <p className={git.note} role="alert">
          {state.remotesError}
        </p>
      ) : state.remotes?.length === 0 ? (
        <p className={git.note}>This repository has no remote.</p>
      ) : (
        remote && (
          <div className={styles.remote}>
            {state.remotes && state.remotes.length > 1 ? (
              <Select
                label="Remote"
                value={remote.name}
                options={state.remotes.map(({ name }) => name)}
                onChange={(name) => githubStore.setState({ remote: name })}
              />
            ) : (
              <strong>{remote.name}</strong>
            )}
            <span title={remote.pushUrl ?? undefined}>
              {remote.pushUrl ?? "Unavailable"}
            </span>
          </div>
        )
      )}
      {state.busy && (
        <p className={git.note} role="status">
          {state.busy === "fetch"
            ? "Fetching…"
            : state.busy === "push"
              ? "Pushing…"
              : "Creating the pull request…"}
        </p>
      )}
      <header className={git.sectionHeader}>
        <h3>Pull Requests</h3>
        <IconButton
          size="sm"
          label="Refresh Pull Requests"
          onClick={run("github.refresh")}
        >
          <RefreshCw size={13} />
        </IconButton>
        <IconButton
          size="sm"
          label="Create Pull Request"
          disabled={!status?.authenticated || !branch || !!state.busy}
          onClick={run("github.createPullRequest")}
        >
          <GitPullRequest size={13} />
        </IconButton>
      </header>
      {state.statusError ? (
        <p className={git.note} role="alert">
          {state.statusError}
        </p>
      ) : !status ? null : !status.installed || !status.authenticated ? (
        <div className={styles.problem} role="alert">
          <p>{status.problem}</p>
          {status.fix && <p>{status.fix}</p>}
        </div>
      ) : (
        <>
          <p className={git.note}>
            GitHub CLI {status.version ?? "Unavailable"} signed in as{" "}
            {status.accounts
              .filter(
                (account) => account.active && account.state === "success",
              )
              .map(
                (account) =>
                  `${account.login ?? "Unavailable"} (${account.host})`,
              )
              .join(", ")}
          </p>
          {state.pullsError ? (
            <p className={git.note} role="alert">
              {state.pullsError}
            </p>
          ) : state.pulls && state.pulls.length === 0 ? (
            <p className={git.note}>No pull requests from {branch}.</p>
          ) : (
            state.pulls && (
              <ul className={styles.pulls} aria-label="Pull requests">
                {state.pulls.map((pull) => (
                  <PullRequestRow
                    key={pull.number}
                    session={session}
                    pull={pull}
                  />
                ))}
              </ul>
            )
          )}
        </>
      )}
    </section>
  );
}
