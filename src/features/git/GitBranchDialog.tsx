import { useEffect, useState } from "react";
import { Button, TextInput } from "../../design/primitives/controls";
import { ModalFrame } from "../../design/primitives/Dialog";
import { HostError } from "../../host/connection";
import type { GitSession } from "./GitSession";
import styles from "./git.module.css";

type Submission = { submit(name: string): Promise<void>; close(): void };

export function GitBranchDialog({ session }: { session: GitSession }) {
  const [dialog, setDialog] = useState<Submission>();
  const [name, setName] = useState("");
  const [error, setError] = useState("");
  const [busy, setBusy] = useState(false);

  useEffect(
    () =>
      session.forwardBranchPrompt(
        (submit) =>
          new Promise((resolve) => {
            setName("");
            setError("");
            setBusy(false);
            setDialog({
              submit,
              close: () => {
                setDialog(undefined);
                resolve();
              },
            });
          }),
      ),
    [session],
  );

  if (!dialog) return null;
  return (
    <ModalFrame
      label="Create Git Branch"
      cancel={() => {
        if (!busy) dialog.close();
      }}
    >
      <form
        className={styles.branchForm}
        onSubmit={(event) => {
          event.preventDefault();
          if (busy) return;
          setBusy(true);
          void dialog
            .submit(name)
            .then(dialog.close)
            .catch((cause: unknown) => {
              setError(HostError.from(cause).message);
              setBusy(false);
            });
        }}
      >
        <h2>Create Git Branch</h2>
        <TextInput
          aria-label="Branch name"
          value={name}
          data-initial-focus=""
          onChange={(event) => {
            setName(event.target.value);
            setError("");
          }}
        />
        {error && (
          <p className={styles.error} role="alert">
            {error}
          </p>
        )}
        <div>
          <Button type="button" disabled={busy} onClick={dialog.close}>
            Cancel
          </Button>
          <Button
            type="submit"
            variant="primary"
            disabled={busy || !name.trim()}
          >
            Create Branch
          </Button>
        </div>
      </form>
    </ModalFrame>
  );
}
