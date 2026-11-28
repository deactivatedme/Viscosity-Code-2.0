import { Button } from "../../design/primitives/controls";
import { TerminalPane } from "../terminal/TerminalPane";
import { useAction } from "../../shell/useAction";
import { remoteTerminalStore } from "./remoteTerminals";
import type { RemoteTerminals } from "./remoteTerminals";
import styles from "./remote.module.css";

export function RemoteTerminalPanel({ session }: { session: RemoteTerminals }) {
  const { tabs, active } = remoteTerminalStore();
  return (
    <section className={styles.terminal} aria-label="Remote terminal panel">
      <header aria-label="Remote terminal tabs">
        {tabs.map((tab) => (
          <Tab
            key={tab.terminalId}
            tab={tab}
            session={session}
            active={active === tab.terminalId}
          />
        ))}
      </header>
      {active && (
        <TerminalPane
          key={active}
          session={session}
          tab={active}
          id={active}
          active
          index={0}
        />
      )}
    </section>
  );
}
function Tab({
  tab,
  session,
  active,
}: {
  tab: { terminalId: string; label: string };
  session: RemoteTerminals;
  active: boolean;
}) {
  const select = useAction(
    `remote.focusTerminal:${tab.terminalId}`,
    "Focus Remote Terminal",
    "Remote",
    () => session.activate(tab.terminalId, tab.terminalId, true),
  );
  const close = useAction(
    `remote.closeTerminal:${tab.terminalId}`,
    "Close Remote Terminal",
    "Remote",
    () => session.close(tab.terminalId),
  );
  return (
    <div className={styles.inline}>
      <Button onClick={select} aria-pressed={active}>
        {tab.label} <small>Remote</small>
      </Button>
      <Button size="sm" aria-label={`Close ${tab.label}`} onClick={close}>
        ×
      </Button>
    </div>
  );
}
