import { visibleAdapters } from "../agents/catalog";
import { Select } from "../../design/primitives/settingsControls";
import { arenaDefaults } from "../agents/defaultAdapter";
import { useSetting } from "../settings/settingsStore";
import { useEffect, useState } from "react";
import { Button, TextInput } from "../../design/primitives/controls";
import { confirm } from "../../design/primitives/Dialog";
import { HostError } from "../../host/connection";
import type { AgentAdapterInfo } from "../../protocol/generated/AgentAdapterInfo";
import type { ArenaCandidate } from "../../protocol/generated/ArenaCandidate";
import type { ArenaSummary } from "../../protocol/generated/ArenaSummary";
import type { GitInfo } from "../../protocol/generated/GitInfo";
import type { EditorSession } from "../editor/EditorSession";
import { agentStore } from "../agents/AgentUI";
import { words } from "../missions/model";
import { useAction } from "../../shell/useAction";
import { showError } from "../../shell/toasts";
import styles from "./arena.module.css";

const editing = (mode: string) =>
  !["plan", "read-only", "read_only"].includes(mode);
function defaults(adapter: AgentAdapterInfo | undefined): ArenaCandidate {
  const value = adapter?.descriptor;
  const modes = value?.permissionModes.filter(({ id }) => editing(id)) ?? [];
  const preferred =
    modes.find(({ id }) => ["acceptEdits", "workspace-write"].includes(id)) ??
    modes.find(({ id }) => id === value?.defaultMode) ??
    modes[0];
  return {
    adapterId: value?.id ?? "",
    model: undefined,
    permissionMode: preferred?.id ?? "",
  };
}
export function ArenaForm({ editor }: { editor: EditorSession }) {
  const host = editor.connection,
    root = editor.workspace.rootPath,
    workspaceId = editor.workspace.id;
  const showCli = useSetting("agents.showCliIntegrations");
  const adapters = visibleAdapters(
    agentStore((state) => state.adapters),
    showCli,
  ).filter(
    ({ status, descriptor }) =>
      status.installed &&
      descriptor.kind !== "http-api" &&
      descriptor.permissionModes.some(({ id }) => editing(id)),
  );
  const [chosen, setChosen] = useState<Array<ArenaCandidate | undefined>>([
    undefined,
    undefined,
  ]);
  const [prompt, setPrompt] = useState("");
  const [validation, setValidation] = useState("");
  const [timeout, setTimeoutValue] = useState(60);
  const [info, setInfo] = useState<GitInfo>();
  const [recent, setRecent] = useState<ArenaSummary[]>([]);
  const [changes, setChanges] = useState(0);
  const [error, setError] = useState("");
  const [busy, setBusy] = useState(false);
  useEffect(() => {
    let live = true;
    void host
      .call("git.info", { root })
      .then(async (info) => {
        const count = info.isRepo
          ? (await host.call("git.status", { root })).files.length
          : 0;
        if (live) {
          setInfo(info);
          setChanges(count);
        }
      })
      .catch(showError);
    void host
      .call("arena.list", { workspaceId })
      .then((items) => {
        if (live) setRecent(items);
      })
      .catch(showError);
    return () => {
      live = false;
    };
  }, [host, root, workspaceId]);
  const ordered = arenaDefaults(
    adapters,
    useSetting("agents.defaultAdapter"),
    showCli,
  );
  const mapped = chosen.map(
    (value, index) => value ?? defaults(ordered[index] ?? ordered[0]),
  );
  let argv: string[] = [];
  let parseError = "";
  if (validation.trim()) {
    try {
      argv = words(validation);
    } catch (error) {
      parseError = HostError.from(error).message;
    }
  }
  const disabled =
    !info?.hasCommits ||
    !prompt.trim() ||
    mapped.some(
      (candidate) => !candidate.adapterId || !candidate.permissionMode,
    ) ||
    busy ||
    !!parseError;
  const start = useAction(
    "arena.create",
    "Start Arena",
    "Arena",
    async () => {
      setBusy(true);
      setError("");
      try {
        const result = await host.call("arena.create", {
          workspaceId,
          prompt: prompt.trim(),
          contestants: mapped,
          validation: argv.length ? { argv, timeoutSecs: timeout } : undefined,
        });
        editor.openArena(result.arena.id);
      } catch (error) {
        setError(HostError.from(error).message);
      } finally {
        setBusy(false);
      }
    },
    disabled,
  );
  const add = useAction(
    "arena.addContestant",
    "Add Contestant",
    "Arena",
    () => setChosen((items) => [...items, undefined]),
    chosen.length >= 4,
  );
  return (
    <section className={styles.view} aria-label="New Arena">
      <h2>Compare Agents</h2>
      {info && (!info.isRepo || !info.hasCommits) && (
        <p role="alert">
          Open a Git repository with a commit to start an arena.
        </p>
      )}
      <p>
        Contestants start from HEAD in separate worktrees. {changes} uncommitted{" "}
        {changes === 1 ? "change is" : "changes are"} left out.
      </p>
      <form
        className={styles.form}
        onSubmit={(event) => {
          event.preventDefault();
          start();
        }}
      >
        <label>
          Prompt
          <textarea
            value={prompt}
            onChange={(event) => setPrompt(event.target.value)}
            required
          />
        </label>
        <fieldset>
          <legend>Contestants</legend>
          {mapped.map((candidate, index) => (
            <Candidate
              key={index}
              position={index}
              candidate={candidate}
              adapters={adapters}
              update={(value) =>
                setChosen((prior) =>
                  prior.map((entry, at) => (at === index ? value : entry)),
                )
              }
              remove={
                mapped.length > 2
                  ? () =>
                      setChosen((prior) =>
                        prior.filter((_, at) => at !== index),
                      )
                  : undefined
              }
            />
          ))}
          <Button size="sm" disabled={chosen.length >= 4} onClick={add}>
            Add Contestant
          </Button>
        </fieldset>
        <label>
          Validation command
          <TextInput
            value={validation}
            onChange={(event) => setValidation(event.target.value)}
            placeholder="node --test"
          />
        </label>
        {parseError && <p role="alert">{parseError}</p>}
        {argv.length > 0 && (
          <label>
            Timeout in seconds
            <TextInput
              type="number"
              min={1}
              max={3600}
              value={timeout}
              onChange={(event) => setTimeoutValue(Number(event.target.value))}
            />
          </label>
        )}
        {error && <p role="alert">{error}</p>}
        <div>
          <Button type="submit" variant="primary" disabled={disabled}>
            Start Arena
          </Button>
        </div>
      </form>
      {!!recent.length && (
        <section>
          <h3>Recent arenas</h3>
          {recent.map((entry) => (
            <Recent key={entry.id} arena={entry} editor={editor} />
          ))}
        </section>
      )}
    </section>
  );
}
function Candidate({
  position,
  candidate,
  adapters,
  update,
  remove,
}: {
  position: number;
  candidate: ArenaCandidate;
  adapters: AgentAdapterInfo[];
  update(value: ArenaCandidate): void;
  remove?: () => void;
}) {
  const selected = adapters.find(
    ({ descriptor }) => descriptor.id === candidate.adapterId,
  );
  const modes =
    selected?.descriptor.permissionModes.filter(({ id }) => editing(id)) ?? [];
  const drop = useAction(
    `arena.remove:${position}`,
    "Remove Contestant",
    "Arena",
    () => remove?.(),
    !remove,
  );
  async function change(mode: string) {
    const chosen = modes.find(({ id }) => id === mode);
    if (
      chosen?.dangerous &&
      (await confirm({
        title: "Use a higher-risk permission mode?",
        body: `${chosen.label} · ${chosen.description}`,
        cancelId: "cancel",
        actions: [
          { id: "use", label: "Use Mode" },
          { id: "cancel", label: "Cancel" },
        ],
      })) !== "use"
    )
      return;
    update({ ...candidate, permissionMode: mode });
  }
  return (
    <div className={styles.candidate}>
      <strong>Contestant {position + 1}</strong>
      <div className={styles.field}>
        <span>Adapter {position + 1}</span>
        <Select
          label={`Adapter ${position + 1}`}
          value={candidate.adapterId}
          placeholder="No editing adapters available"
          disabled={!adapters.length}
          options={adapters.map(({ descriptor }) => descriptor.id)}
          format={(id) =>
            adapters.find(({ descriptor }) => descriptor.id === id)?.descriptor
              .name ?? id
          }
          onChange={(id) =>
            update(
              defaults(adapters.find(({ descriptor }) => descriptor.id === id)),
            )
          }
        />
      </div>
      <label>
        Model {position + 1}
        <TextInput
          value={candidate.model ?? ""}
          onChange={(event) =>
            update({ ...candidate, model: event.target.value || undefined })
          }
        />
      </label>
      <div className={styles.field}>
        <span>Permission mode {position + 1}</span>
        <Select
          label={`Permission mode ${position + 1}`}
          value={candidate.permissionMode}
          options={modes.map((mode) => mode.id)}
          format={(id) => modes.find((mode) => mode.id === id)?.label ?? id}
          describe={(id) => modes.find((mode) => mode.id === id)?.description}
          onChange={(id) => void change(id).catch(showError)}
        />
      </div>
      {remove && (
        <Button size="sm" onClick={drop}>
          Remove
        </Button>
      )}
    </div>
  );
}
function Recent({
  arena,
  editor,
}: {
  arena: ArenaSummary;
  editor: EditorSession;
}) {
  const open = useAction(
    `arena.recent:${arena.id}`,
    "Open Arena",
    "Arena",
    () => editor.openArena(arena.id),
  );
  return (
    <Button size="sm" onClick={open}>
      {arena.prompt.split("\n")[0]} · {arena.status}
    </Button>
  );
}
