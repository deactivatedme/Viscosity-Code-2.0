import { useLayoutEffect, useRef, useState } from "react";
import { Button, TextInput } from "../../design/primitives/controls";
import { ModalFrame } from "../../design/primitives/Dialog";
import { HostError } from "../../host/connection";
import { registerCommand, runCommand } from "../../shell/commands";
import { showError } from "../../shell/toasts";
import styles from "./workspace.module.css";

export function FolderDialog({
  open,
  dismiss,
}: {
  open(path: string): Promise<boolean>;
  dismiss(): void;
}) {
  const input = useRef<HTMLInputElement>(null);
  const busy = useRef(false);
  const [pending, setPending] = useState(false);
  const [error, setError] = useState<string>();

  useLayoutEffect(() => {
    const stopDismiss = registerCommand({
      category: "Workspace",
      id: "workspace.cancelOpen",
      title: "Cancel",
      hidden: true,
      when: () => !busy.current,
      run: dismiss,
    });
    const stopOpen = registerCommand({
      category: "Workspace",
      id: "workspace.confirmOpen",
      title: "Open Folder",
      hidden: true,
      when: () => !busy.current,
      async run() {
        if (!input.current?.reportValidity()) return;
        const path = input.current.value;
        busy.current = true;
        setPending(true);
        setError(undefined);
        try {
          if (await open(path)) dismiss();
        } catch (error) {
          setError(HostError.from(error).message);
          showError(error);
        } finally {
          busy.current = false;
          setPending(false);
        }
      },
    });
    return () => {
      stopDismiss();
      stopOpen();
    };
  }, [open, dismiss]);

  return (
    <ModalFrame
      label="Folder path on host"
      cancel={() => void runCommand("workspace.cancelOpen")}
    >
      <form
        className={styles.folderForm}
        onSubmit={(event) => {
          event.preventDefault();
          void runCommand("workspace.confirmOpen");
        }}
      >
        <label id="folder-label" htmlFor="folder-path">
          Folder path on host
        </label>
        <TextInput
          id="folder-path"
          ref={input}
          data-initial-focus=""
          required
          aria-describedby={error ? "folder-error" : undefined}
          aria-invalid={!!error}
        />
        {error && (
          <p id="folder-error" className={styles.error}>
            {error}
          </p>
        )}
        <div className={styles.dialogFooter}>
          <Button
            disabled={pending}
            onClick={() => void runCommand("workspace.cancelOpen")}
          >
            Cancel
          </Button>
          <Button variant="primary" type="submit" disabled={pending}>
            Open
          </Button>
        </div>
      </form>
    </ModalFrame>
  );
}
