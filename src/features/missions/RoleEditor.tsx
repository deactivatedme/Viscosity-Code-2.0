import { useId } from "react";
import { TextInput } from "../../design/primitives/controls";
import { confirm } from "../../design/primitives/Dialog";
import { Select } from "../../design/primitives/settingsControls";
import type { AgentAdapterInfo } from "../../protocol/generated/AgentAdapterInfo";
import type { Role } from "../../protocol/generated/Role";
import { ON_TRUST, onTrust } from "../agents/sessionFacts";
import { ACCEPT, CANCEL } from "./MissionUI";
import styles from "./missions.module.css";

export function missionRole(
  adapter: AgentAdapterInfo | undefined,
  editing: boolean,
): Role {
  if (!adapter)
    return {
      adapterId: "",
      model: null,
      permissionMode: "",
      instructions: null,
    };
  const { id, permissionModes, defaultMode } = adapter.descriptor;
  const preferred = editing
    ? ["acceptEdits", "workspace-write"]
    : ["plan", "read-only", "ask"];
  return {
    adapterId: id,
    model: id === "claude-code" ? "haiku" : null,
    instructions: null,
    permissionMode:
      preferred.find((id) => permissionModes.some((mode) => mode.id === id)) ??
      defaultMode,
  };
}

export function RoleEditor({
  label,
  adapters,
  value,
  change,
  editing = false,
}: {
  label: string;
  adapters: AgentAdapterInfo[];
  value: Role;
  change(value: Role): void;
  editing?: boolean;
}) {
  const id = useId();
  const adapter = adapters.find(
    ({ descriptor }) => descriptor.id === value.adapterId,
  );
  const modes = adapter?.descriptor.permissionModes ?? [];
  async function permission(id: string) {
    const mode = modes.find((m) => m.id === id);
    if (!mode) return;
    if (
      mode.dangerous &&
      (await confirm({
        title: `Use ${mode.label} mode?`,
        body: mode.description,
        actions: [{ ...ACCEPT, label: "Use mode" }, CANCEL],
        cancelId: CANCEL.id,
      })) !== ACCEPT.id
    )
      return;
    change({ ...value, permissionMode: id });
  }
  const roleAdapters = adapters.filter(
    ({ descriptor }) => !editing || descriptor.kind !== "http-api",
  );
  return (
    <fieldset className={styles.role}>
      <legend>{label}</legend>
      <div>
        <span>Adapter</span>
        <Select
          label={`${label} adapter`}
          value={value.adapterId}
          placeholder="Choose an installed adapter"
          options={roleAdapters.map(({ descriptor }) => descriptor.id)}
          format={(id) =>
            roleAdapters.find(({ descriptor }) => descriptor.id === id)
              ?.descriptor.name ?? id
          }
          describe={(id) =>
            roleAdapters.find(({ descriptor }) => descriptor.id === id)?.status
              .installed
              ? undefined
              : "Not installed"
          }
          isDisabled={(id) =>
            !roleAdapters.find(({ descriptor }) => descriptor.id === id)?.status
              .installed
          }
          onChange={(id) =>
            change(
              missionRole(
                adapters.find(({ descriptor }) => descriptor.id === id),
                editing,
              ),
            )
          }
        />
      </div>
      <label>
        Model
        <TextInput
          aria-label={`${label} model`}
          value={value.model ?? ""}
          list={id}
          placeholder="Default"
          // An ACP agent lists its models only once a session has started.
          disabled={
            adapter?.descriptor.capabilities.manifest?.modelDiscovery ===
            "per-session"
          }
          onChange={(event) =>
            change({ ...value, model: event.target.value || null })
          }
        />
        <datalist id={id}>
          {adapter?.descriptor.modelSuggestions.map((model) => (
            <option key={model} value={model} />
          ))}
        </datalist>
      </label>
      <div>
        <span>Permission mode</span>
        <Select
          label={`${label} permission mode`}
          value={value.permissionMode}
          options={modes
            .filter(
              (mode) =>
                !editing || !["plan", "read-only", "ask"].includes(mode.id),
            )
            .map((mode) => mode.id)}
          format={(id) => modes.find((mode) => mode.id === id)?.label ?? id}
          disabled={!adapter}
          onChange={(id) => void permission(id)}
        />
        {!editing && onTrust(adapter?.descriptor, value.permissionMode) && (
          <small className={styles.muted}>{ON_TRUST}</small>
        )}
      </div>
      <label className={styles.instructions}>
        Instructions
        <TextInput
          aria-label={`${label} instructions`}
          value={value.instructions ?? ""}
          onChange={(event) =>
            change({ ...value, instructions: event.target.value || null })
          }
        />
      </label>
    </fieldset>
  );
}
