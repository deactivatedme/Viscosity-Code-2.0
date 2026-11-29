import { visibleAdapters } from "../agents/catalog";
import { contributed, extensions } from "../extensions/contributions";
import { useEffect, useState } from "react";
import { confirm, ModalFrame } from "../../design/primitives/Dialog";
import { Button, TextInput } from "../../design/primitives/controls";
import { Switch } from "../../design/primitives/settingsControls";
import { HostError, type HostConnection } from "../../host/connection";
import type { AgentAdapterInfo } from "../../protocol/generated/AgentAdapterInfo";
import type { MissionUI } from "../missions/MissionUI";
import { missionRole, RoleEditor } from "../missions/RoleEditor";
import {
  defaultMissionOptions,
  useMissionOptions,
} from "../missions/MissionOptionsEditor";
import { defaultAdapter } from "../agents/defaultAdapter";
import { createMission } from "../missions/createMission";
import { useSetting } from "../settings/settingsStore";
import { stackStore } from "../stack/StackUI";
import { exportCrew, portableWorkflow } from "../share/model";
import { ShareButton } from "../share/ShareButton";
import { showError } from "../../shell/toasts";
import {
  completeCrew,
  substitute,
  validateTemplate,
  type Workflow,
} from "./model";
import { deleteWorkflow, readWorkflows, saveWorkflow } from "./settings";
import styles from "./workflows.module.css";

export const starterName = "Plan → Implement → Test → Review → Merge proposal";

export function WorkflowsPanel({
  host,
  mission,
}: {
  host: HostConnection;
  mission?: MissionUI;
}) {
  const local = readWorkflows(useSetting("workflows.items"));
  const fromExtension = contributed(
    extensions((state) => state.manifests),
    "workflows",
  )
    .flatMap(({ extension, item }) =>
      readWorkflows([item]).map((workflow) => ({
        workflow,
        source: extension.name,
      })),
    )
    .filter(({ workflow }) => !local.some(({ id }) => id === workflow.id));
  const attribution = new Map(
    fromExtension.map(({ workflow, source }) => [workflow.id, source]),
  );
  const items = [...local, ...fromExtension.map(({ workflow }) => workflow)];
  const preferred = useSetting("agents.defaultAdapter"),
    showCli = useSetting("agents.showCliIntegrations");
  const accounts = stackStore((state) => state.accounts);
  const [adapters, setAdapters] = useState<AgentAdapterInfo[]>([]);
  const [editing, setEditing] = useState<Workflow>();
  const [running, setRunning] = useState<Workflow>();
  useEffect(() => {
    let live = true;
    void host
      .call("agents.adapters", {})
      .then(({ adapters }) => {
        if (live) setAdapters(adapters);
      })
      .catch(showError);
    return () => {
      live = false;
    };
  }, [host]);
  const first = defaultAdapter(adapters, preferred, showCli);
  const implementation = defaultAdapter(
    adapters.filter(({ descriptor }) => descriptor.kind !== "http-api"),
    preferred,
    showCli,
  );

  function add(starter: boolean) {
    setEditing({
      id: crypto.randomUUID(),
      name: starter ? starterName : "",
      goalTemplate: starter ? "{{goal}}" : "",
      variables: starter ? [{ name: "goal", label: "Goal" }] : [],
      crew: {
        planner: missionRole(first, false),
        implementers: [missionRole(implementation, true)],
        reviewer: starter ? missionRole(first, false) : null,
      },
      options: defaultMissionOptions,
    });
  }

  async function remove(item: Workflow) {
    if (
      (await confirm({
        title: `Delete ${item.name}?`,
        body: "Missions already created from this workflow will remain.",
        cancelId: "cancel",
        actions: [
          { id: "delete", label: "Delete" },
          { id: "cancel", label: "Cancel" },
        ],
      })) === "delete"
    )
      await deleteWorkflow(item.id);
  }

  return (
    <section className={styles.view} aria-label="Workflows">
      <h2>Workflows</h2>
      <div className={styles.row}>
        <Button variant="primary" onClick={() => add(false)}>
          New Workflow
        </Button>
        <Button onClick={() => add(true)}>{starterName}</Button>
      </div>
      {items.map((workflow) => (
        <article
          key={workflow.id}
          className={styles.card}
          aria-label={workflow.name}
        >
          <h3>{workflow.name}</h3>
          {attribution.has(workflow.id) && (
            <small>{attribution.get(workflow.id)}</small>
          )}
          {workflow.description && <p>{workflow.description}</p>}
          {!completeCrew(workflow.crew) && (
            <p>Choose agents before running this workflow.</p>
          )}
          <div className={styles.row}>
            <Button
              size="sm"
              disabled={!mission || !completeCrew(workflow.crew)}
              title={
                !mission ? "Open a workspace to run this workflow" : undefined
              }
              onClick={() => setRunning(workflow)}
            >
              Run
            </Button>
            <Button
              size="sm"
              disabled={attribution.has(workflow.id)}
              onClick={() => setEditing(workflow)}
            >
              Edit
            </Button>
            <Button
              size="sm"
              onClick={() =>
                setEditing({
                  ...workflow,
                  id: crypto.randomUUID(),
                  name: workflow.name + " copy",
                })
              }
            >
              Duplicate
            </Button>
            <Button
              size="sm"
              disabled={attribution.has(workflow.id)}
              onClick={() => void remove(workflow).catch(showError)}
            >
              Delete
            </Button>
            <ShareButton
              item={() =>
                portableWorkflow(workflow, exportCrew(workflow.crew, accounts))
              }
              disabled={!completeCrew(workflow.crew)}
            />
          </div>
        </article>
      ))}
      {editing && (
        <WorkflowEditor
          key={editing.id}
          value={editing}
          adapters={visibleAdapters(adapters, showCli)}
          close={() => setEditing(undefined)}
        />
      )}
      {running && mission && (
        <RunWorkflow
          workflow={running}
          mission={mission}
          close={() => setRunning(undefined)}
        />
      )}
    </section>
  );
}

function WorkflowEditor({
  value,
  adapters,
  close,
}: {
  value: Workflow;
  adapters: AgentAdapterInfo[];
  close(): void;
}) {
  const [draft, setDraft] = useState(value);
  const [error, setError] = useState<string>();
  const [busy, setBusy] = useState(false);
  const options = useMissionOptions(value.options);
  const first = adapters.find(
    ({ status, descriptor }) =>
      status.installed && descriptor.kind !== "http-api",
  );
  const crew = draft.crew;
  const change = (patch: Partial<Workflow>) => setDraft({ ...draft, ...patch });
  const changeCrew = (patch: Partial<Workflow["crew"]>) =>
    change({ crew: { ...crew, ...patch } });
  async function save() {
    if (busy) return;
    setBusy(true);
    try {
      if (!draft.name.trim()) throw new Error("Enter a name.");
      validateTemplate(draft.goalTemplate, draft.variables);
      await saveWorkflow({ ...draft, options: options.options });
      close();
    } catch (error) {
      setError(HostError.from(error).message);
    } finally {
      setBusy(false);
    }
  }
  return (
    <form
      className={styles.form}
      aria-label="Workflow editor"
      onSubmit={(event) => {
        event.preventDefault();
        void save();
      }}
    >
      <h3>{draft.name || "New Workflow"}</h3>
      <TextInput
        aria-label="Workflow name"
        placeholder="Name"
        value={draft.name}
        onChange={(event) => change({ name: event.target.value })}
      />
      <TextInput
        aria-label="Description"
        placeholder="Description"
        value={draft.description ?? ""}
        onChange={(event) => change({ description: event.target.value })}
      />
      <label>
        Goal template
        <textarea
          aria-label="Goal template"
          rows={4}
          value={draft.goalTemplate}
          onChange={(event) => change({ goalTemplate: event.target.value })}
        />
      </label>
      <h3>Variables</h3>
      {draft.variables.map((variable, index) => {
        const edit = (patch: Partial<typeof variable>) =>
          change({
            variables: draft.variables.map((item, at) =>
              at === index ? { ...item, ...patch } : item,
            ),
          });
        return (
          <div className={styles.row} key={index}>
            <TextInput
              aria-label={`Variable name ${index + 1}`}
              value={variable.name}
              onChange={(event) => edit({ name: event.target.value })}
            />
            <TextInput
              aria-label={`Variable label ${index + 1}`}
              value={variable.label}
              onChange={(event) => edit({ label: event.target.value })}
            />
            <TextInput
              aria-label={`Default value ${index + 1}`}
              value={variable.default ?? ""}
              onChange={(event) =>
                edit({ default: event.target.value || undefined })
              }
            />
            <Button
              size="sm"
              type="button"
              onClick={() =>
                change({
                  variables: draft.variables.filter((_, at) => at !== index),
                })
              }
            >
              Remove Variable
            </Button>
          </div>
        );
      })}
      <Button
        type="button"
        onClick={() =>
          change({ variables: [...draft.variables, { name: "", label: "" }] })
        }
      >
        Add Variable
      </Button>
      <RoleEditor
        label="Planner"
        adapters={adapters}
        value={crew.planner}
        change={(planner) => changeCrew({ planner })}
      />
      {crew.implementers.map((value, index) => (
        <div key={index}>
          <RoleEditor
            label={`Implementer ${index + 1}`}
            editing
            adapters={adapters}
            value={value}
            change={(next) =>
              changeCrew({
                implementers: crew.implementers.map((item, at) =>
                  index === at ? next : item,
                ),
              })
            }
          />
          {crew.implementers.length > 1 && (
            <Button
              size="sm"
              type="button"
              onClick={() =>
                changeCrew({
                  implementers: crew.implementers.filter(
                    (_, at) => at !== index,
                  ),
                })
              }
            >
              Remove Implementer
            </Button>
          )}
        </div>
      ))}
      <Button
        size="sm"
        type="button"
        disabled={crew.implementers.length >= 4}
        onClick={() =>
          changeCrew({
            implementers: [...crew.implementers, missionRole(first, true)],
          })
        }
      >
        Add Implementer
      </Button>
      <div className={styles.row}>
        Reviewer{" "}
        <Switch
          label="Reviewer"
          checked={!!crew.reviewer}
          onChange={(enabled) =>
            changeCrew({ reviewer: enabled ? missionRole(first, false) : null })
          }
        />
      </div>
      {crew.reviewer && (
        <RoleEditor
          label="Reviewer"
          adapters={adapters}
          value={crew.reviewer}
          change={(reviewer) => changeCrew({ reviewer })}
        />
      )}
      {options.fields}
      {error && (
        <p role="alert" className={styles.error}>
          {error}
        </p>
      )}
      <div className={styles.row}>
        <Button type="button" onClick={close}>
          Cancel
        </Button>
        <Button
          type="submit"
          variant="primary"
          disabled={busy || options.invalid}
        >
          Save Workflow
        </Button>
      </div>
    </form>
  );
}

function RunWorkflow({
  workflow,
  mission,
  close,
}: {
  workflow: Workflow;
  mission: MissionUI;
  close(): void;
}) {
  const [values, setValues] = useState(
    Object.fromEntries(
      workflow.variables.map(({ name, default: value }) => [name, value]),
    ),
  );
  const [error, setError] = useState<string>();
  const [busy, setBusy] = useState(false);
  async function start() {
    if (busy) return;
    setBusy(true);
    try {
      const goal = substitute(
        workflow.goalTemplate,
        workflow.variables,
        values,
      );
      const result = await createMission(mission.host, {
        workspaceId: mission.editor.workspace.id,
        goal,
        crew: workflow.crew,
        options: workflow.options,
      });
      if (result) {
        mission.open(result.id);
        close();
      }
    } catch (error) {
      setError(HostError.from(error).message);
    } finally {
      setBusy(false);
    }
  }
  return (
    <ModalFrame label={`Run ${workflow.name}`} cancel={close}>
      <form
        className={styles.form}
        onSubmit={(event) => {
          event.preventDefault();
          void start();
        }}
      >
        <h2>Run {workflow.name}</h2>
        {workflow.variables.map(({ name, label }) => (
          <label key={name}>
            {label}
            <TextInput
              aria-label={label}
              value={values[name] ?? ""}
              onChange={(event) =>
                setValues({ ...values, [name]: event.target.value })
              }
            />
          </label>
        ))}
        {error && (
          <p role="alert" className={styles.error}>
            {error}
          </p>
        )}
        <div className={styles.row}>
          <Button type="button" onClick={close}>
            Cancel
          </Button>
          <Button type="submit" variant="primary" disabled={busy}>
            Start Mission
          </Button>
        </div>
      </form>
    </ModalFrame>
  );
}
