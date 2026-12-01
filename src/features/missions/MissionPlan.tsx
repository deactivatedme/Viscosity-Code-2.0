import { useState } from "react";
import { HostError } from "../../host/connection";
import type { MissionDetails } from "../../protocol/generated/MissionDetails";
import type { MissionPlanStep } from "../../protocol/generated/MissionPlanStep";
import { agentStore } from "../agents/AgentUI";
import type { MissionUI } from "./MissionUI";
import { MissionButton } from "./commandButton";
import { cleanStep, taskStep } from "./model";
import { PlanEditor } from "./PlanEditor";
import styles from "./missions.module.css";

export function MissionPlan({
  data,
  ui,
}: {
  data: MissionDetails;
  ui: MissionUI;
}) {
  const adapters = agentStore((state) => state.adapters);
  const [draft, setDraft] = useState<MissionPlanStep[]>(() =>
    data.tasks.map(taskStep),
  );
  const [error, setError] = useState("");
  const [busy, setBusy] = useState(false);
  const id = data.mission.id;
  async function save(approve: boolean) {
    setBusy(true);
    setError("");
    try {
      await ui.host.call("missions.updatePlan", {
        missionId: id,
        tasks: draft.map(cleanStep),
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
      <PlanEditor
        id={id}
        draft={draft}
        setDraft={setDraft}
        adapters={adapters}
      />
      {error && (
        <p role="alert" className={styles.error}>
          {error}
        </p>
      )}
      <div className={styles.actions}>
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
