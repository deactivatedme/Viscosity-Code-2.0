import { useRef, useState } from "react";
import { TextInput } from "../../design/primitives/controls";
import {
  MultiSelect,
  NumberInput,
  Select,
  Switch,
} from "../../design/primitives/settingsControls";
import { HostError } from "../../host/connection";
import type { AgentAdapterInfo } from "../../protocol/generated/AgentAdapterInfo";
import type { MissionPlanStep } from "../../protocol/generated/MissionPlanStep";
import type { MissionTaskSpec } from "../../protocol/generated/MissionTaskSpec";
import { MissionButton } from "./commandButton";
import { quote } from "./MissionOptionsEditor";
import { emptySpec, lines, words } from "./model";
import { RoleEditor, missionRole } from "./RoleEditor";
import styles from "./missions.module.css";

/** The editable task list: of a planned mission before approval, or written by the user. */
export function PlanEditor({
  id,
  draft,
  setDraft,
  adapters,
}: {
  id: string;
  draft: MissionPlanStep[];
  setDraft(update: (old: MissionPlanStep[]) => MissionPlanStep[]): void;
  adapters: AgentAdapterInfo[];
}) {
  // Rows keep their local state (drafts, errors, open details) when they move: key by row
  // identity, carried over to the edited copy, not by position.
  const rows = useRef({ ids: new WeakMap<MissionPlanStep, number>(), next: 0 });
  function rowKey(task: MissionPlanStep) {
    let key = rows.current.ids.get(task);
    if (key === undefined) {
      key = rows.current.next++;
      rows.current.ids.set(task, key);
    }
    return key;
  }
  function change(index: number, update: Partial<MissionPlanStep>) {
    setDraft((old) =>
      old.map((task, i) => {
        if (i !== index) return task;
        const edited = { ...task, ...update };
        rows.current.ids.set(edited, rowKey(task));
        return edited;
      }),
    );
  }
  function move(index: number, offset: number) {
    setDraft((old) => {
      const order = [...old];
      [order[index], order[index + offset]] = [
        order[index + offset],
        order[index],
      ];
      return order;
    });
  }
  return (
    <>
      <div className={styles.planScroll}>
        <table className={styles.plan}>
          <thead>
            <tr>
              <th>Key</th>
              <th>Title</th>
              <th>Description</th>
              <th>Dependencies</th>
              <th>Order</th>
            </tr>
          </thead>
          <tbody>
            {draft.map((task, index) => (
              <tr key={rowKey(task)}>
                <td>
                  <TextInput
                    aria-label={`Task ${index + 1} key`}
                    value={task.key}
                    onChange={(event) =>
                      change(index, { key: event.target.value })
                    }
                  />
                </td>
                <td>
                  <TextInput
                    aria-label={`Task ${index + 1} title`}
                    value={task.title}
                    onChange={(event) =>
                      change(index, { title: event.target.value })
                    }
                  />
                </td>
                <td>
                  <textarea
                    aria-label={`Task ${index + 1} description`}
                    value={task.description}
                    rows={2}
                    onChange={(event) =>
                      change(index, { description: event.target.value })
                    }
                  />
                  <details className={styles.disclosure}>
                    <summary>Task {index + 1} details</summary>
                    <TaskSpecFields
                      label={`Task ${index + 1}`}
                      spec={{ ...emptySpec(), ...task.spec }}
                      adapters={adapters}
                      change={(spec) => change(index, { spec })}
                    />
                  </details>
                </td>
                <td>
                  <MultiSelect
                    label={`Task ${index + 1} dependencies`}
                    value={task.dependsOn}
                    options={draft
                      .filter((_, at) => index !== at)
                      .map(({ key }) => key)}
                    onChange={(dependsOn) => change(index, { dependsOn })}
                  />
                </td>
                <td>
                  <div className={styles.actions}>
                    <MissionButton
                      command={`${id}.plan.${index}.up`}
                      label="Move up"
                      aria-label={`Move up task ${index + 1}`}
                      size="sm"
                      disabled={index === 0}
                      action={() => move(index, -1)}
                    >
                      ↑
                    </MissionButton>
                    <MissionButton
                      command={`${id}.plan.${index}.down`}
                      label="Move down"
                      aria-label={`Move down task ${index + 1}`}
                      size="sm"
                      disabled={index === draft.length - 1}
                      action={() => move(index, 1)}
                    >
                      ↓
                    </MissionButton>
                    <MissionButton
                      command={`${id}.plan.${index}.remove`}
                      label="Remove task"
                      size="sm"
                      action={() =>
                        setDraft((old) => old.filter((_, i) => i !== index))
                      }
                    >
                      Remove
                    </MissionButton>
                  </div>
                </td>
              </tr>
            ))}
          </tbody>
        </table>
      </div>
      <MissionButton
        command={id + ".plan.add"}
        label="Add Task"
        action={() =>
          setDraft((old) => {
            const key =
              Array.from({ length: 12 }, (_, i) => `t${i + 1}`).find(
                (key) => !old.some((t) => t.key === key),
              ) ?? "";
            return [
              ...old,
              {
                key,
                title: "",
                description: "",
                dependsOn: [],
                files: [],
                spec: emptySpec(),
              },
            ];
          })
        }
        disabled={draft.length >= 12}
      />
    </>
  );
}

const LISTS = [
  ["scope", "Scope (paths it may change, one per line)"],
  ["interfaces", "Required interfaces (one per line)"],
  ["acceptance", "Acceptance criteria (one per line)"],
  ["docs", "Documentation paths (one per line)"],
] as const;

function TaskSpecFields({
  label,
  spec,
  adapters,
  change,
}: {
  label: string;
  spec: MissionTaskSpec;
  adapters: AgentAdapterInfo[];
  change(spec: MissionTaskSpec): void;
}) {
  const editors = adapters.filter(
    ({ descriptor, status }) =>
      status.installed && descriptor.kind !== "http-api",
  );
  const validation =
    spec.completion?.kind === "validation" ? spec.completion : null;
  // What the user typed, kept only while the stored command is still the one it was typed
  // for: rows are keyed by position, so after a move or removal this row shows another task.
  const [typed, setTyped] = useState<{
    text: string;
    argv: string;
    error: string;
  }>();
  const stored = JSON.stringify(validation?.argv ?? null);
  const own = typed?.argv === stored ? typed : undefined;
  const command = own?.text ?? validation?.argv.map(quote).join(" ") ?? "";
  const commandError = own?.error ?? "";
  const [priorityError, setPriorityError] = useState<string>();
  function setValidation(text: string) {
    try {
      const argv = words(text);
      setTyped({ text, argv: JSON.stringify(argv), error: "" });
      // An empty command is refused by the host with its reason when the plan is sent.
      change({
        ...spec,
        completion: {
          kind: "validation",
          argv,
          timeoutSecs: validation?.timeoutSecs ?? 600,
        },
      });
    } catch (error) {
      setTyped({ text, argv: stored, error: HostError.from(error).message });
    }
  }
  return (
    <div className={styles.formSection}>
      <div className={styles.option}>
        <span>Assign an agent</span>
        <Switch
          label={`${label} assign an agent`}
          checked={!!spec.assignee}
          onChange={(on) =>
            change({
              ...spec,
              assignee: on ? missionRole(editors[0], true) : null,
            })
          }
        />
      </div>
      {spec.assignee && (
        <RoleEditor
          label={`${label} agent`}
          value={spec.assignee}
          adapters={adapters}
          editing
          change={(assignee) => change({ ...spec, assignee })}
        />
      )}
      {LISTS.map(([field, title]) => (
        <label key={field}>
          {title}
          <textarea
            aria-label={`${label} ${field}`}
            rows={2}
            value={spec[field].join("\n")}
            onChange={(event) =>
              change({ ...spec, [field]: lines(event.target.value) })
            }
          />
        </label>
      ))}
      <div>
        <span>Completion</span>
        <Select
          label={`${label} completion`}
          value={spec.completion?.kind ?? ""}
          options={["", "validation", "review_approval"]}
          format={(kind) =>
            ({
              "": "Mission default",
              validation: "Validation command",
              review_approval: "Review approval",
            })[kind] ?? kind
          }
          onChange={(kind) => {
            if (kind === "validation") setValidation(command);
            else
              change({
                ...spec,
                completion: kind === "review_approval" ? { kind } : null,
              });
          }}
        />
      </div>
      {spec.completion?.kind === "validation" && (
        <label>
          Completion command
          <TextInput
            aria-label={`${label} completion command`}
            value={command}
            onChange={(event) => setValidation(event.target.value)}
          />
        </label>
      )}
      {commandError && (
        <p role="alert" className={styles.error}>
          {commandError}
        </p>
      )}
      <label>
        Priority (higher starts first)
        <NumberInput
          label={`${label} priority`}
          value={spec.priority}
          min={-100}
          max={100}
          onChange={(priority) => change({ ...spec, priority })}
          onError={setPriorityError}
        />
      </label>
      {priorityError && (
        <p role="alert" className={styles.error}>
          {priorityError}
        </p>
      )}
    </div>
  );
}
