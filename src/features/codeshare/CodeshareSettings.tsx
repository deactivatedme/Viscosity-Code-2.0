// Settings → Codeshare: default guest permissions (the other Codeshare settings are
// ordinary rows).
import { Switch } from "../../design/primitives/settingsControls";
import { showError } from "../../shell/toasts";
import { setSetting, useSetting } from "../settings/settingsStore";
import type { SharePermissions } from "../../protocol/generated/SharePermissions";
import styles from "../settings/settings.module.css";
import { PERMISSIONS } from "./permissions";

export function defaultPermissions(value: unknown): SharePermissions {
  const record =
    value && typeof value === "object"
      ? (value as Record<string, unknown>)
      : {};
  return {
    edit: record.edit !== false,
    propose: record.propose !== false,
    terminal: record.terminal === true,
    git: record.git === true,
    meteredDirect: record.meteredDirect === true,
  };
}

export function CodeshareDefaults() {
  const permissions = defaultPermissions(
    useSetting("share.defaultPermissions"),
  );
  return (
    <>
      {PERMISSIONS.map(({ key, label, description }) => (
        <div key={key} className={styles.row}>
          <div className={styles.description}>
            <p>Default: {label}</p>
            <div>{description}</div>
            <code>share.defaultPermissions.{key}</code>
          </div>
          <div className={styles.control}>
            <Switch
              label={`Default ${label} permission`}
              checked={permissions[key]}
              onChange={(value) =>
                void setSetting(
                  "share.defaultPermissions",
                  { ...permissions, [key]: value },
                  "user",
                ).catch(showError)
              }
            />
          </div>
        </div>
      ))}
    </>
  );
}
