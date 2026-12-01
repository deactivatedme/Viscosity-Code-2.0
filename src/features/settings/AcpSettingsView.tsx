import { useState } from "react";
import { Button, TextInput } from "../../design/primitives/controls";
import { HostError } from "../../host/connection";
import { builtinAgentIds, validCustomAgents } from "./acpSettings";
import type { CustomAgent } from "./acpSettings";
import { registry } from "./registry";
import { setSetting, useSetting } from "./settingsStore";
import styles from "./settings.module.css";

const key = "agents.acp.custom";

export function AcpSettings() {
  const saved = useSetting(key);
  const agents = validCustomAgents(saved, true) ? saved : [];
  const [draft, setDraft] = useState<{
    index: number;
    id: string;
    name: string;
    command: string;
    args: string;
  }>();
  const [error, setError] = useState("");
  const [busy, setBusy] = useState(false);

  async function write(next: CustomAgent[]) {
    if (busy) return;
    const taken = next.find((agent) => builtinAgentIds.has(agent.id));
    if (taken) {
      setError(
        `The ID ${taken.id} is now used by a built-in agent. Rename or remove “${taken.name}” first.`,
      );
      return;
    }
    if (!validCustomAgents(next)) {
      setError(
        "Enter a unique ID using 1–32 lowercase letters, numbers or hyphens, and enter a name and command.",
      );
      return;
    }
    setBusy(true);
    try {
      await setSetting(key, next);
      setDraft(undefined);
      setError("");
    } catch (cause) {
      setError(HostError.from(cause).message);
    } finally {
      setBusy(false);
    }
  }

  function save() {
    if (!draft) return;
    const { index, id, name, command, args } = draft;
    let parsed: unknown;
    try {
      parsed = JSON.parse(args);
    } catch {
      setError("Arguments must be a JSON array of strings.");
      return;
    }
    if (
      !Array.isArray(parsed) ||
      !parsed.every((value: unknown) => typeof value === "string")
    ) {
      setError("Arguments must be a JSON array of strings.");
      return;
    }
    const next = [...agents];
    next[index] = { id, name, command, args: parsed };
    void write(next);
  }

  return (
    <section className={styles.acp} aria-label={registry[key].title}>
      <h2>{registry[key].title}</h2>
      <p>{registry[key].description}</p>
      {agents.map((agent, index) => (
        <div className={styles.acpRow} key={agent.id}>
          <span>{agent.name}</span>
          <code>{agent.command}</code>
          {builtinAgentIds.has(agent.id) ? (
            <span role="alert">
              ID {agent.id} is now a built-in agent. Rename or remove this
              entry.
            </span>
          ) : null}
          <Button
            size="sm"
            disabled={busy}
            onClick={() => {
              setError("");
              setDraft({ ...agent, index, args: JSON.stringify(agent.args) });
            }}
          >
            Edit {agent.name}
          </Button>
          <Button
            size="sm"
            disabled={busy}
            onClick={() => void write(agents.filter((_, at) => at !== index))}
          >
            Remove {agent.name}
          </Button>
        </div>
      ))}
      {draft ? (
        <form
          onSubmit={(event) => {
            event.preventDefault();
            save();
          }}
        >
          {(["id", "name", "command", "args"] as const).map((field) => (
            <label key={field}>
              {
                {
                  id: "ID",
                  name: "Name",
                  command: "Command",
                  args: "Arguments (JSON array)",
                }[field]
              }
              <TextInput
                value={draft[field]}
                onChange={(event) =>
                  setDraft({ ...draft, [field]: event.target.value })
                }
              />
            </label>
          ))}
          <div className={styles.acpRow}>
            <Button type="submit" disabled={busy} variant="primary">
              Save ACP agent
            </Button>
            <Button
              type="button"
              onClick={() => {
                setDraft(undefined);
                setError("");
              }}
            >
              Cancel
            </Button>
          </div>
        </form>
      ) : (
        <Button
          size="sm"
          disabled={busy || agents.length >= 20}
          onClick={() =>
            setDraft({
              index: agents.length,
              id: "",
              name: "",
              command: "",
              args: "[]",
            })
          }
        >
          Add ACP agent
        </Button>
      )}
      {error && (
        <p className={styles.error} role="alert">
          {error}
        </p>
      )}
    </section>
  );
}
