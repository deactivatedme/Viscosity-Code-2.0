import guide from "../../../docs/REMOTE_SETUP.md?raw";
import setup from "../../../packaging/server/setup.sh?raw";
import unit from "../../../packaging/server/viscosityd.service?raw";
import { Button } from "../../design/primitives/controls";
import { ModalFrame } from "../../design/primitives/Dialog";
import { showToast } from "../../shell/toasts";
import { useAction } from "../../shell/useAction";
import styles from "./remote.module.css";

const files = [
  ["Server setup guide", guide],
  ["setup.sh", setup],
  ["viscosityd.service", unit],
] as const;

function File({ name, text }: { name: string; text: string }) {
  const copy = useAction(
    `remote.manualSetup.copy:${name}`,
    `Copy ${name}`,
    "Remote",
    async () => {
      // Absent outside a secure context, e.g. the UI served over plain http to another machine.
      if (!navigator.clipboard) throw new Error("Clipboard is unavailable");
      await navigator.clipboard.writeText(text);
      showToast(`Copied ${name}.`);
    },
  );
  return (
    <section aria-label={name}>
      <div className={styles.inline}>
        <h3>{name}</h3>
        <Button onClick={copy}>Copy</Button>
      </div>
      <pre tabIndex={0}>{text}</pre>
    </section>
  );
}

/**
 * The server setup guide and the two files it installs, as built into this copy of the
 * app. The `viscosityd` program is not among them: a build without a helper has none.
 */
export function ManualSetup({ close }: { close(): void }) {
  return (
    <ModalFrame label="Manual server setup" cancel={close}>
      <div className={styles.form}>
        <h2>Manual server setup</h2>
        <p>
          “Install by hand” in the guide below needs three files on the server:
          setup.sh and viscosityd.service, shown here in full, and the
          viscosityd program in this app’s version. The program is in the
          viscosityd-linux-x64 artifact of the release build that produced the
          installers, or is built from the source with “cargo build --release -p
          viscosityd” on a machine of the server’s platform.
        </p>
        {files.map(([name, text]) => (
          <File key={name} name={name} text={text} />
        ))}
        <div className={styles.actions}>
          <Button variant="primary" onClick={close}>
            Close
          </Button>
        </div>
      </div>
    </ModalFrame>
  );
}
