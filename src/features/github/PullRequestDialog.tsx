import { useCallback, useState } from "react";
import { Button, TextInput } from "../../design/primitives/controls";
import { ModalFrame } from "../../design/primitives/Dialog";
import { HostError } from "../../host/connection";
import { useAction } from "../../shell/useAction";
import { githubStore } from "./GithubSession";
import type { PullRequestDraft } from "./GithubSession";
import git from "../git/git.module.css";
import styles from "./github.module.css";

function Form({ initial }: { initial: PullRequestDraft }) {
  const session = githubStore((state) => state.session);
  const busy = githubStore((state) => state.busy === "create");
  const [draft, setDraft] = useState(initial);
  const [error, setError] = useState("");
  const edit = (change: Partial<PullRequestDraft>) => {
    setDraft((current) => ({ ...current, ...change }));
    setError("");
  };
  const invalid = !draft.title.trim()
    ? "Enter a title."
    : !draft.base.trim()
      ? "Enter the branch to merge into."
      : draft.base.trim() === draft.head
        ? "The base must differ from the branch."
        : undefined;
  const submit = useAction(
    "github.pullRequest.submit",
    "Create Pull Request on GitHub",
    "GitHub",
    useCallback(async () => {
      try {
        await session?.create({ ...draft, base: draft.base.trim() });
      } catch (cause) {
        setError(HostError.from(cause).message);
      }
    }, [session, draft]),
    !!invalid || busy,
  );
  const close = () => {
    if (!busy) session?.closeCreate();
  };
  return (
    <ModalFrame label="Create Pull Request" cancel={close}>
      <form
        className={`${git.branchForm} ${styles.form}`}
        onSubmit={(event) => {
          event.preventDefault();
          submit();
        }}
      >
        <h2>Create Pull Request</h2>
        <p className={git.note}>
          From <strong>{draft.head}</strong>. The branch must already be pushed.
          The GitHub CLI publishes the pull request with your account when you
          select Create; nothing is merged.
        </p>
        <label>
          Base branch
          <TextInput
            aria-label="Base branch"
            value={draft.base}
            onChange={(event) => edit({ base: event.target.value })}
          />
        </label>
        <label>
          Title
          <TextInput
            aria-label="Pull request title"
            data-initial-focus=""
            value={draft.title}
            onChange={(event) => edit({ title: event.target.value })}
          />
        </label>
        <label>
          Description
          <textarea
            aria-label="Pull request description"
            rows={8}
            value={draft.body}
            onChange={(event) => edit({ body: event.target.value })}
          />
        </label>
        <label className={styles.check}>
          <input
            type="checkbox"
            checked={draft.draft}
            onChange={(event) => edit({ draft: event.target.checked })}
          />
          Create as a draft
        </label>
        {(error || (invalid && draft.title)) && (
          <p className={git.error} role="alert">
            {error || invalid}
          </p>
        )}
        <div>
          <Button type="button" disabled={busy} onClick={close}>
            Cancel
          </Button>
          <Button type="submit" variant="primary" disabled={!!invalid || busy}>
            Create Pull Request
          </Button>
        </div>
      </form>
    </ModalFrame>
  );
}

export function PullRequestDialog() {
  const draft = githubStore((state) => state.draft);
  return draft ? <Form initial={draft} /> : null;
}
