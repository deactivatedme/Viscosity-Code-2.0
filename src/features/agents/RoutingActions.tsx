import { useEffect, useState } from "react";
import { Button } from "../../design/primitives/controls";
import { ModalFrame } from "../../design/primitives/Dialog";
import { Select } from "../../design/primitives/settingsControls";
import type { AgentSession } from "../../protocol/generated/AgentSession";
import type { RoutingResult } from "../../protocol/generated/RoutingResult";
import type { TaskKind } from "../../protocol/generated/TaskKind";
import { registerCommand, runCommand } from "../../shell/commands";
import { showError } from "../../shell/toasts";
import { tasks, taskTitle } from "../stack/routingModel";
import { agentStore } from "./AgentUI";
import type { AgentUI } from "./AgentUI";
import styles from "./agents.module.css";

function RankedList({ result }: { result: RoutingResult }) {
  return (
    <>
      {result.ranked.length > 0 && (
        <ol>
          {result.ranked.map((row) => (
            <li key={row.adapterId}>
              <strong>{row.name}</strong>
              {row.metered && " · metered"}
              <small>{row.reasons.join(" · ")}</small>
            </li>
          ))}
        </ol>
      )}
      {result.excluded.length > 0 && (
        <>
          <h3>Excluded</h3>
          <ul>
            {result.excluded.map((row) => (
              <li key={row.adapterId}>
                {row.name} · {row.reason}
              </li>
            ))}
          </ul>
        </>
      )}
    </>
  );
}

export function RoutingHint({
  ui,
  session,
}: {
  ui: AgentUI;
  session: AgentSession;
}) {
  const policy = agentStore((state) => state.policy);
  const kind = session.taskKind ?? "edit";
  const [result, setResult] = useState<RoutingResult>();
  useEffect(() => {
    let active = true;
    void ui
      .recommend(kind, session.workspaceId)
      .then((value) => {
        if (active) setResult(value);
      })
      .catch((error: unknown) => {
        if (active) showError(error);
      });
    return () => {
      active = false;
    };
  }, [ui, kind, policy, session.workspaceId]);
  const top = result?.ranked[0];
  const id = "agents.routing.recommend." + session.id;
  useEffect(
    () =>
      registerCommand({
        id,
        title: "Apply recommended agent",
        category: "Agents",
        hidden: true,
        when: () => !!top && top.adapterId !== session.adapterId,
        run: () => {
          if (top)
            return ui
              .update({ sessionId: session.id, adapterId: top.adapterId })
              .catch(showError);
        },
      }),
    [top, id, session.id, session.adapterId, ui],
  );
  return (
    <div className={styles.routingHint}>
      <Select
        label="Task kind"
        value={kind}
        options={tasks}
        format={(value) => taskTitle[value as TaskKind]}
        onChange={(value) =>
          void ui
            .update({ sessionId: session.id, taskKind: value as TaskKind })
            .catch(showError)
        }
      />
      {top && (
        <Button
          size="sm"
          disabled={top.adapterId === session.adapterId}
          onClick={() => void runCommand(id)}
        >
          Recommended: {top.name}
        </Button>
      )}
      {result && (
        <details className={styles.reasons}>
          <summary>Why?</summary>
          <div>
            <RankedList result={result} />
          </div>
        </details>
      )}
    </div>
  );
}

type Offer = { result: RoutingResult; manual: boolean };
export function SwitchAgent({
  ui,
  source,
  offer,
  close,
}: {
  ui: AgentUI;
  source: AgentSession;
  offer: Offer;
  close(): void;
}) {
  const [target, setTarget] = useState<string>();
  const [busy, setBusy] = useState(false);
  const command = "agents.handoff.confirm";
  useEffect(
    () =>
      registerCommand({
        id: command,
        title: "Hand Off",
        category: "Agents",
        hidden: true,
        when: () => !!target && !busy,
        run: async () => {
          if (!target) return;
          setBusy(true);
          try {
            if (await ui.handoff(source.id, target, !offer.manual)) close();
          } catch (error) {
            showError(error);
          } finally {
            setBusy(false);
          }
        },
      }),
    [target, busy, ui, source.id, close, offer.manual],
  );
  return (
    <ModalFrame
      label={offer.manual ? "Hand Off to Another Agent" : "Switch Agent"}
      cancel={close}
    >
      <div className={styles.handoffDialog}>
        <h2>{offer.manual ? "Hand Off to Another Agent" : "Switch Agent"}</h2>
        {offer.result.ranked.length === 0 && <p>No eligible agents.</p>}
        {offer.result.ranked.map((row) => (
          <label key={row.adapterId}>
            <input
              type="radio"
              name="handoff"
              value={row.adapterId}
              checked={target === row.adapterId}
              onChange={() => setTarget(row.adapterId)}
            />
            <span>
              <strong>{row.name}</strong>
              {row.metered && " · metered"}
              <small>{row.reasons.join(" · ")}</small>
            </span>
          </label>
        ))}
        <RankedList result={{ ranked: [], excluded: offer.result.excluded }} />
        <div className={styles.actions}>
          <Button onClick={close}>Cancel</Button>
          <Button
            disabled={!target || busy}
            variant="primary"
            onClick={() => void runCommand(command)}
          >
            Hand Off
          </Button>
        </div>
      </div>
    </ModalFrame>
  );
}

export function HandoffCard({
  session,
  target,
}: {
  session: AgentSession;
  target: string;
}) {
  const passport = session.handoff;
  if (!passport) return null;
  return (
    <section aria-label="Handoff" className={styles.handoffCard}>
      <h3>
        Handoff · {passport.sourceAdapterName} → {target}
      </h3>
      <p>Transferred visible messages and the list of changed files.</p>
      <p>
        The previous provider’s internal session state and hidden reasoning
        cannot be transferred.
      </p>
      <details>
        <summary>Context Passport</summary>
        <pre>{passport.markdown}</pre>
      </details>
    </section>
  );
}
