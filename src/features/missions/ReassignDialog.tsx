import { useState } from "react";
import { Button } from "../../design/primitives/controls";
import { ModalFrame } from "../../design/primitives/Dialog";
import { HostError } from "../../host/connection";
import type { Mission } from "../../protocol/generated/Mission";
import type { MissionTask } from "../../protocol/generated/MissionTask";
import type { Role } from "../../protocol/generated/Role";
import { agentStore } from "../agents/AgentUI";
import { confirmMetered, meteredRequest } from "../stack/metered";
import { useMissionCommand } from "./commandButton";
import type { MissionUI } from "./MissionUI";
import { RoleEditor, missionRole } from "./RoleEditor";
import styles from "./missions.module.css";

/** Gives a stopped task to another agent, which continues in the same worktree and branch. */
export function ReassignDialog({
  ui,
  mission,
  task,
  close,
}: {
  ui: MissionUI;
  mission: Mission;
  task: MissionTask;
  close(): void;
}) {
  const adapters = agentStore((state) => state.adapters);
  const current =
    task.spec.assignee ?? mission.crew.implementers[task.implementerIndex ?? 0];
  const [role, setRole] = useState<Role>(() =>
    missionRole(
      adapters.find(
        ({ descriptor, status }) =>
          status.installed &&
          descriptor.kind !== "http-api" &&
          descriptor.id !== current?.adapterId,
      ),
      true,
    ),
  );
  const [reason, setReason] = useState(task.error ?? "");
  const [error, setError] = useState("");
  const invalid = !role.adapterId || !reason.trim();
  async function reassign() {
    setError("");
    const params = {
      missionId: mission.id,
      key: task.key,
      role,
      reason,
    };
    try {
      try {
        await ui.host.call("missions.reassignTask", params);
      } catch (failure) {
        const request = meteredRequest(failure);
        if (!request) throw failure;
        if (!(await confirmMetered(request.message))) return;
        await ui.host.call("missions.reassignTask", {
          ...params,
          confirmMetered: true,
        });
      }
      close();
    } catch (failure) {
      setError(HostError.from(failure).message);
    }
  }
  const submit = useMissionCommand(
    `${mission.id}.${task.key}.reassign.submit`,
    "Reassign Task",
    reassign,
    invalid,
  );
  return (
    <ModalFrame label="Reassign Task" cancel={close}>
      <form
        className={styles.modal}
        onSubmit={(event) => {
          event.preventDefault();
          submit();
        }}
      >
        <h2>Reassign {task.title}</h2>
        <p className={styles.muted}>
          The new agent continues in the same worktree and branch with a handoff
          package of what was done, the test results and the remaining work.
        </p>
        <RoleEditor
          label="New agent"
          value={role}
          adapters={adapters}
          editing
          change={setRole}
        />
        <label>
          Reason
          <textarea
            aria-label="Reason"
            rows={3}
            value={reason}
            onChange={(event) => setReason(event.target.value)}
          />
        </label>
        {error && (
          <p role="alert" className={styles.error}>
            {error}
          </p>
        )}
        <Button type="submit" variant="primary" disabled={invalid}>
          Reassign Task
        </Button>
      </form>
    </ModalFrame>
  );
}
