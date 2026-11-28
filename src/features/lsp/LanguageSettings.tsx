import { useState } from "react";
import { Button } from "../../design/primitives/controls";
import { HostError } from "../../host/connection";
import type { JsonValue } from "../../protocol/generated/serde_json/JsonValue";
import { useAction } from "../../shell/useAction";
import { setSetting, useSetting } from "../settings/settingsStore";
import styles from "./lsp.module.css";

export function LanguageSettings() {
  const stored = useSetting("lsp.servers");
  const [draft, setDraft] = useState<string>();
  const [error, setError] = useState<string>();
  const save = useAction(
    "lsp.saveOverrides",
    "Save Language Server Overrides",
    "Language Server",
    async () => {
      if (draft === undefined) return;
      try {
        const value: unknown = JSON.parse(draft);
        if (typeof value !== "object" || value === null || Array.isArray(value))
          throw new Error("Enter a JSON object keyed by language ID.");
        await setSetting("lsp.servers", value as Record<string, JsonValue>);
        setDraft(undefined);
        setError(undefined);
      } catch (reason) {
        setError(HostError.from(reason).message);
      }
    },
    draft === undefined,
  );
  return (
    <details className={styles.overrides}>
      <summary>Language server overrides</summary>
      <p>
        Enter a JSON object with a command, an args array and an optional
        disabled flag for each language ID.
      </p>
      <textarea
        aria-label="Language server overrides JSON"
        value={draft ?? JSON.stringify(stored, null, 2)}
        onChange={(event) => setDraft(event.target.value)}
        rows={7}
      />
      {error && <p role="alert">{error}</p>}
      <Button onClick={save} disabled={draft === undefined}>
        Save Overrides
      </Button>
    </details>
  );
}
