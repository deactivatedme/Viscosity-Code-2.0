import { useEffect, useState } from "react";
import { Button } from "../../design/primitives/controls";
import { ModalFrame } from "../../design/primitives/Dialog";
import { Select } from "../../design/primitives/settingsControls";
import type { AgentSession } from "../../protocol/generated/AgentSession";
import type { HandoffPackage } from "../../protocol/generated/HandoffPackage";
import type { HandoffRecord } from "../../protocol/generated/HandoffRecord";
import type { RoutingResult } from "../../protocol/generated/RoutingResult";
import type { TaskKind } from "../../protocol/generated/TaskKind";
import { registerCommand, runCommand } from "../../shell/commands";
import { showError } from "../../shell/toasts";
import { tasks, taskTitle } from "../stack/routingModel";
import { agentStore } from "./AgentUI";
import type { AgentUI } from "./AgentUI";
import { draft, edits, preselected } from "./handoffOffer";
import type { HandoffDraft } from "./handoffOffer";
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

function Items({ title, items }: { title: string; items: string[] }) {
  if (!items.length) return null;
  return (
    <>
      <dt>{title}</dt>
      <dd>
        <ul>
          {items.map((item, index) => (
            <li key={index}>{item}</li>
          ))}
        </ul>
      </dd>
    </>
  );
}

/** A handoff package, field by field; a field with no source is not shown. */
export function PackageView({ value }: { value: HandoffPackage }) {
  const repo = value.repository;
  return (
    <dl className={styles.handoffPackage}>
      {value.objective && (
        <>
          <dt>Objective</dt>
          <dd>{value.objective}</dd>
        </>
      )}
      {value.requirements && (
        <>
          <dt>Original requirements</dt>
          <dd>{value.requirements}</dd>
        </>
      )}
      <Items title="Acceptance criteria" items={value.acceptanceCriteria} />
      {repo && (
        <>
          <dt>Working directory</dt>
          <dd>
            {repo.cwd}
            {repo.worktree && <small>Worktree: {repo.worktree}</small>}
            {repo.branch && <small>Branch: {repo.branch}</small>}
            {repo.head && <small>Head: {repo.head}</small>}
          </dd>
        </>
      )}
      <Items title="Relevant files" items={value.relevantFiles} />
      {value.changes && (
        <>
          <dt>Git diff</dt>
          <dd>
            <pre>{value.changes.stat}</pre>
            {value.changes.patch && (
              <details>
                <summary>
                  Patch{value.changes.truncated && " (cut to fit the handoff)"}
                </summary>
                <pre>{value.changes.patch}</pre>
              </details>
            )}
          </dd>
        </>
      )}
      <Items title="Completed steps" items={value.completedSteps} />
      <Items title="Remaining work" items={value.remainingWork} />
      <Items
        title="Commands and tests executed"
        items={value.tests.map(
          (test) =>
            `${test.command}: ${test.status} (${
              test.exitCode === undefined
                ? "exit code not reported"
                : `exit ${test.exitCode}`
            })`,
        )}
      />
      <Items title="Known failures" items={value.knownFailures} />
      <Items title="Decisions" items={value.decisions} />
      <Items title="Next actions" items={value.nextActions} />
    </dl>
  );
}

const fields: [keyof HandoffDraft, string, string][] = [
  ["objective", "Objective", ""],
  ["requirements", "Original requirements", ""],
  ["acceptanceCriteria", "Acceptance criteria", "One per line"],
  ["decisions", "Decisions", "One per line"],
  ["nextActions", "Next actions", "One per line"],
];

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
  const [target, setTarget] = useState(() => preselected(offer.result));
  const [busy, setBusy] = useState(false);
  const [observed, setObserved] = useState<HandoffPackage>();
  const [problem, setProblem] = useState<string>();
  const [text, setText] = useState<HandoffDraft>();
  useEffect(() => {
    let active = true;
    ui.handoffPreview(source.id).then(
      (value) => {
        if (!active) return;
        setObserved(value);
        setText(draft(value));
      },
      (error: unknown) => {
        if (active)
          setProblem(error instanceof Error ? error.message : String(error));
      },
    );
    return () => {
      active = false;
    };
  }, [ui, source.id]);
  const command = "agents.handoff.confirm";
  useEffect(
    () =>
      registerCommand({
        id: command,
        title: "Hand Off",
        category: "Agents",
        hidden: true,
        when: () => !!target && !!text && !busy,
        run: async () => {
          if (!target || !text) return;
          setBusy(true);
          try {
            if (await ui.handoff(source.id, target, !offer.manual, edits(text)))
              close();
          } catch (error) {
            showError(error);
          } finally {
            setBusy(false);
          }
        },
      }),
    [target, text, busy, ui, source.id, close, offer.manual],
  );
  const title = offer.manual ? "Hand Off to Another Agent" : "Hand Off To…";
  return (
    <ModalFrame label={title} cancel={close}>
      <div className={styles.handoffDialog}>
        <h2>{title}</h2>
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
        <h3>Handoff package</h3>
        {problem && <p role="alert">{problem}</p>}
        {!problem && !text && <p>Reading the session…</p>}
        {text && (
          <div className={styles.instructions}>
            {fields.map(([key, label, hint]) => (
              <label key={key} className={styles.handoffField}>
                <span>
                  {label}
                  {hint && <small>{hint}</small>}
                </span>
                <textarea
                  aria-label={label}
                  rows={key === "objective" || key === "requirements" ? 3 : 2}
                  value={text[key]}
                  onChange={(event) =>
                    setText({ ...text, [key]: event.target.value })
                  }
                />
              </label>
            ))}
          </div>
        )}
        {observed && (
          <details>
            <summary>Observed by the host</summary>
            <PackageView
              value={{
                ...observed,
                objective: undefined,
                requirements: undefined,
              }}
            />
          </details>
        )}
        <div className={styles.actions}>
          <Button onClick={close}>Cancel</Button>
          <Button
            disabled={!target || !text || busy}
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
      <p>
        Transferred the handoff package and the visible conversation. The
        previous provider’s internal session state and hidden reasoning cannot
        be transferred.
      </p>
      <details>
        <summary>Handoff package</summary>
        <pre>{passport.markdown}</pre>
      </details>
    </section>
  );
}

/** The handoffs this session took part in, read from the host. */
export function HandoffHistory({
  ui,
  session,
}: {
  ui: AgentUI;
  session: AgentSession;
}) {
  const [records, setRecords] = useState<HandoffRecord[]>([]);
  const sessions = agentStore((state) => state.sessions);
  useEffect(() => {
    let active = true;
    ui.handoffs(session.id).then(
      (value) => {
        if (active) setRecords(value);
      },
      (error: unknown) => {
        if (active) showError(error);
      },
    );
    return () => {
      active = false;
    };
  }, [ui, session]);
  const outgoing = records.filter(
    (record) => record.sourceSessionId === session.id,
  );
  if (!outgoing.length) return null;
  const title = (id: string) =>
    sessions.find((item) => item.id === id)?.title ?? "Unavailable";
  return (
    <section aria-label="Handoffs" className={styles.handoffCard}>
      {outgoing.map((record) => (
        <details key={record.id}>
          <summary>
            Handed off to “{title(record.targetSessionId)}” ·{" "}
            {new Date(record.createdAt).toLocaleString()} ·{" "}
            {record.initiator === "fallback" ? "after an error" : "by hand"}
          </summary>
          <PackageView value={record.package} />
        </details>
      ))}
    </section>
  );
}
