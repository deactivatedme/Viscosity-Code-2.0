import { useState } from "react";
import type { AgentSession } from "../../protocol/generated/AgentSession";
import type { CapabilityManifest } from "../../protocol/generated/CapabilityManifest";
import styles from "./agents.module.css";
import {
  capabilityRows,
  environmentLabel,
  lifecycleText,
  shownLifecycle,
} from "./sessionFacts";

/** The fifteen capabilities of an agent; what it cannot do reads "Unavailable". */
export function CapabilityList({
  manifest,
  settled,
}: {
  manifest: CapabilityManifest | undefined;
  settled?: CapabilityManifest;
}) {
  const rows = capabilityRows(manifest, settled);
  if (!rows.length)
    return <p className={styles.muted}>Capabilities: Unavailable</p>;
  return (
    <dl className={styles.capabilities} aria-label="Agent capabilities">
      {rows.map((row) => (
        <div key={row.key} data-support={row.support}>
          <dt>{row.label}</dt>
          <dd>{row.text}</dd>
        </div>
      ))}
    </dl>
  );
}

/** Where a session is, where it runs and what its agent can do, under the session header. */
export function SessionFacts({
  session,
  server,
  recovering,
  manifest,
  settled,
}: {
  session: AgentSession;
  /** The attached server's name; absent for the local backend. */
  server: string | undefined;
  recovering: boolean;
  manifest: CapabilityManifest | undefined;
  settled?: CapabilityManifest;
}) {
  const [open, setOpen] = useState(false);
  const unavailable = capabilityRows(manifest, settled).filter(
    ({ support }) => support === "unsupported",
  ).length;
  const state = shownLifecycle(session, recovering);
  return (
    <div className={styles.facts} aria-label="Session details">
      <span data-lifecycle={state}>{lifecycleText(session, recovering)}</span>
      <span title="Execution environment">
        {environmentLabel(session, server)}
      </span>
      <span title="Git branch of the working directory">
        {session.branch ?? "Branch unavailable"}
        {session.worktree && ` · worktree ${session.worktree}`}
      </span>
      <button
        type="button"
        className={styles.factsToggle}
        aria-expanded={open}
        onClick={() => setOpen((value) => !value)}
      >
        {manifest
          ? `Capabilities · ${unavailable} unavailable`
          : "Capabilities"}
      </button>
      {session.task && session.task !== session.title && (
        <span className={styles.factsWide} title="Task description">
          {session.task}
        </span>
      )}
      {session.lastError && (
        <span className={styles.factsWide} data-error="true" role="status">
          Last error: {session.lastError}
        </span>
      )}
      {open && (
        <div className={styles.factsWide}>
          <CapabilityList manifest={manifest} settled={settled} />
        </div>
      )}
    </div>
  );
}
