import { useState } from "react";
import { ModalFrame } from "../../design/primitives/Dialog";
import { Button, TextInput } from "../../design/primitives/controls";
import type { Crew } from "../../protocol/generated/Crew";
import type { MissionOptions } from "../../protocol/generated/MissionOptions";
import { showError, showToast } from "../../shell/toasts";
import { saveWorkflow } from "./settings";
import styles from "./workflows.module.css";

export function SaveWorkflowDialog({
  goal,
  crew,
  options,
  close,
}: {
  goal: string;
  crew: Crew;
  options: MissionOptions;
  close(): void;
}) {
  const [name, setName] = useState("");
  const [busy, setBusy] = useState(false);
  return (
    <ModalFrame label="Save as Workflow" cancel={close}>
      <form
        className={styles.form}
        onSubmit={(event) => {
          event.preventDefault();
          if (busy || !name.trim()) return;
          setBusy(true);
          void saveWorkflow({
            id: crypto.randomUUID(),
            name: name.trim(),
            goalTemplate: goal,
            crew,
            options,
            variables: [],
          })
            .then(() => {
              showToast("Workflow saved");
              close();
            })
            .catch(showError)
            .finally(() => setBusy(false));
        }}
      >
        <h2>Save as Workflow</h2>
        <TextInput
          aria-label="Workflow name"
          value={name}
          onChange={(event) => setName(event.target.value)}
          data-initial-focus=""
        />
        <div className={styles.row}>
          <Button type="button" onClick={close}>
            Cancel
          </Button>
          <Button
            type="submit"
            variant="primary"
            disabled={busy || !name.trim()}
          >
            Save Workflow
          </Button>
        </div>
      </form>
    </ModalFrame>
  );
}
