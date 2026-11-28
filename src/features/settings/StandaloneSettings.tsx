import { useText } from "../voice/strings";
import { X } from "lucide-react";
import { IconButton } from "../../design/primitives/controls";
import type { HostConnection } from "../../host/connection";
import { runCommand } from "../../shell/commands";
import { SettingsView } from "./SettingsView";
import styles from "./settings.module.css";

export function StandaloneSettings({ host }: { host: HostConnection }) {
  const label = useText("settings.title");
  return (
    <div className={styles.standalone}>
      <div className={styles.standaloneTab} role="tablist">
        <span role="tab" aria-selected="true">
          {label}
        </span>
        <IconButton
          size="sm"
          label="Close Settings"
          onClick={() => void runCommand("settings.close")}
        >
          <X size={14} />
        </IconButton>
      </div>
      <section role="tabpanel" aria-label={label}>
        <SettingsView host={host} open={() => {}} />
      </section>
    </div>
  );
}
