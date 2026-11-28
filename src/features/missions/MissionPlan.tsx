import { useState } from "react";
import { TextInput } from "../../design/primitives/controls";
import { HostError } from "../../host/connection";
import type { MissionDetails } from "../../protocol/generated/MissionDetails";
import type { MissionPlanStep } from "../../protocol/generated/MissionPlanStep";
import type { MissionUI } from "./MissionUI";
import { MissionButton } from "./commandButton";
import styles from "./missions.module.css";

export function MissionPlan({
  data,
  ui,
}: {
  data: MissionDetails;
  ui: MissionUI;
}) {
  const [draft, setDraft] = useState<MissionPlanStep[]>(() =>
    data.tasks.map(({ key, title, description, dependsOn, files }) => ({
      key,
      title,
      description,
      dependsOn,
      files,
    })),
  );
  const [error, setError] = useState("");
  const [busy, setBusy] = useState(false);
  const id = data.mission.id;
  function change(index: number, update: Partial<MissionPlanStep>) {
    setDraft((old) =>
      old.map((task, i) => (i === index ? { ...task, ...update } : task)),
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
  async function save(approve: boolean) {
    setBusy(true);
    setError("");
    try {
      await ui.host.call("missions.updatePlan", {
        missionId: id,
        tasks: draft,
      });
      if (approve)
        await ui.host.call("missions.approvePlan", { missionId: id });
      await ui.get(id);
    } catch (error) {
      setError(HostError.from(error).message);
    } finally {
      setBusy(false);
    }
  }
  return (
    <section aria-label="Mission plan" className={styles.section}>
      <h2>Review the plan</h2>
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
              <tr key={index}>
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
                </td>
                <td>
                  <select
                    multiple
                    className={styles.select}
                    aria-label={`Task ${index + 1} dependencies`}
                    value={task.dependsOn}
                    onChange={(event) =>
                      change(index, {
                        dependsOn: Array.from(
                          event.target.selectedOptions,
                          ({ value }) => value,
                        ),
                      })
                    }
                  >
                    {draft
                      .filter((_, at) => index !== at)
                      .map(({ key }, at) => (
                        <option key={at} value={key}>
                          {key}
                        </option>
                      ))}
                  </select>
                </td>
                <td>
                  <div className={styles.actions}>
                    <MissionButton
                      command={`${id}.plan.${index}.up`}
                      label="Move up"
                      size="sm"
                      disabled={index === 0}
                      action={() => move(index, -1)}
                    >
                      ↑
                    </MissionButton>
                    <MissionButton
                      command={`${id}.plan.${index}.down`}
                      label="Move down"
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
      {error && (
        <p role="alert" className={styles.error}>
          {error}
        </p>
      )}
      <div className={styles.actions}>
        <MissionButton
          command={id + ".plan.add"}
          label="Add Task"
          action={() => {
            const key =
              Array.from({ length: 12 }, (_, i) => `t${i + 1}`).find(
                (key) => !draft.some((t) => t.key === key),
              ) ?? "";
            setDraft([
              ...draft,
              { key, title: "", description: "", dependsOn: [], files: [] },
            ]);
          }}
          disabled={busy || draft.length >= 12}
        />
        <MissionButton
          command={id + ".plan.save"}
          label="Save Plan"
          action={() => save(false)}
          disabled={busy}
        />
        <MissionButton
          command={id + ".plan.approve"}
          label="Approve Plan"
          variant="primary"
          action={() => save(true)}
          disabled={busy}
        />
      </div>
    </section>
  );
}
