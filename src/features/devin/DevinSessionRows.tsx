import { runCommand } from "../../shell/commands";
import { useAction } from "../../shell/useAction";
import agents from "../agents/agents.module.css";
import type { DevinSession } from "../../protocol/generated/DevinSession";
import { devinStore } from "./DevinUI";
import { sameSession, sessionTitle, statusText } from "./model";

function SessionRow({
  session,
  relative,
  detailed,
}: {
  session: DevinSession;
  relative(timestamp: string): string;
  detailed: boolean;
}) {
  const { ui, detail } = devinStore();
  const title = sessionTitle(session);
  const open = useAction(
    `devin.show.${session.accountId}.${session.sessionId}`,
    `Show Devin session ${title}`,
    "Devin",
    async () => {
      await runCommand("devin.open");
      await ui?.open(session);
    },
  );
  return (
    <div className={agents.sessionRow}>
      <button
        type="button"
        className={agents.session}
        aria-pressed={!!detail && sameSession(detail, session)}
        onClick={open}
      >
        <span className={agents.sessionTitle}>{title}</span>
        {detailed && (
          <small>
            Devin · {session.environment} · {statusText(session)}
            {session.updatedAt && ` · ${relative(session.updatedAt)}`}
          </small>
        )}
      </button>
    </div>
  );
}

/** Devin cloud sessions this host follows, as rows of the unified session list. */
export function DevinSessionRows({
  relative,
  detailed,
}: {
  relative(timestamp: string): string;
  detailed: boolean;
}) {
  const tracked = devinStore((state) => state.tracked);
  return tracked.map((session) => (
    <SessionRow
      key={`devin:${session.accountId}:${session.sessionId}`}
      session={session}
      relative={relative}
      detailed={detailed}
    />
  ));
}
