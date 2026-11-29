// Shared agent sessions. The owner sees guests' proposals and sends, edits, or dismisses
// them; a guest proposes on subscription-backed agents and sends directly only on API
// accounts the owner funded.
import { useEffect, useState } from "react";
import { useShallow } from "zustand/react/shallow";
import { Button } from "../../design/primitives/controls";
import { HostError } from "../../host/connection";
import { showError } from "../../shell/toasts";
import type { AgentSession } from "../../protocol/generated/AgentSession";
import type { ContextItem } from "../../protocol/generated/ContextItem";
import type { ProposedBy } from "../../protocol/generated/ProposedBy";
import type { SharedSessionInfo } from "../../protocol/generated/SharedSessionInfo";
import type { ShareProposal } from "../../protocol/generated/ShareProposal";
import { codeshareStore } from "./store";
import styles from "./sessions.module.css";

function contextLabel(item: ContextItem, root: string | null) {
  if (item.kind === "projectMemory") return "Project memory";
  const relative =
    root && item.path.startsWith(root)
      ? item.path.slice(root.length + 1)
      : item.path;
  return item.kind === "selection"
    ? `${relative}:${item.startLine}-${item.endLine}`
    : relative;
}

/** "<guest> via <host>" on messages a guest wrote. */
export function ProposedByLabel({ author }: { author?: ProposedBy }) {
  if (!author) return null;
  return (
    <span className={styles.author} data-proposed-by="">
      {author.guestName} via {author.hostName}
    </span>
  );
}

function ProposalCard({ proposal }: { proposal: ShareProposal }) {
  const root = codeshareStore((state) => state.root);
  const [editing, setEditing] = useState(false);
  const [text, setText] = useState(proposal.text);
  const [busy, setBusy] = useState(false);
  const resolve = async (action: "send" | "dismiss") => {
    const controller = codeshareStore.getState().controller;
    if (!controller || busy) return;
    setBusy(true);
    try {
      await controller.host.call("agents.resolveProposal", {
        id: proposal.id,
        action,
        ...(action === "send" && editing ? { text } : {}),
      });
    } catch (error) {
      showError(error);
    } finally {
      setBusy(false);
    }
  };
  return (
    <article
      className={styles.card}
      tabIndex={0}
      aria-label={`${proposal.guestName} proposes`}
      data-proposal={proposal.id}
      onKeyDown={(event) => {
        if (
          event.key === "Enter" &&
          !event.shiftKey &&
          event.target === event.currentTarget
        ) {
          event.preventDefault();
          void resolve("send");
        }
      }}
    >
      <header>
        <strong>{proposal.guestName} proposes</strong>
        <small>
          {new Date(proposal.createdAt).toLocaleTimeString([], {
            hour: "2-digit",
            minute: "2-digit",
          })}
        </small>
      </header>
      {editing ? (
        <textarea
          className={styles.edit}
          aria-label="Edit proposal"
          value={text}
          autoFocus
          onChange={(event) => setText(event.target.value)}
          onKeyDown={(event) => {
            if (event.key === "Enter" && (event.ctrlKey || event.metaKey)) {
              event.preventDefault();
              void resolve("send");
            }
          }}
        />
      ) : (
        <p>{proposal.text}</p>
      )}
      {proposal.context.length > 0 && (
        <div className={styles.chips}>
          {proposal.context.map((item, index) => (
            <span key={index} className={styles.chip}>
              {contextLabel(item, root)}
            </span>
          ))}
        </div>
      )}
      <div className={styles.actions}>
        <Button
          size="sm"
          disabled={busy}
          onClick={() => void resolve("dismiss")}
        >
          Dismiss
        </Button>
        {!editing && (
          <Button size="sm" disabled={busy} onClick={() => setEditing(true)}>
            Edit
          </Button>
        )}
        <Button
          size="sm"
          variant="primary"
          disabled={busy || !text.trim()}
          onClick={() => void resolve("send")}
        >
          Send
        </Button>
      </div>
    </article>
  );
}

/** Owner: pending proposals at the bottom of a shared session. */
export function ProposalCards({ sessionId }: { sessionId: string }) {
  const proposals = codeshareStore(
    useShallow((state) =>
      state.role === "owner"
        ? state.proposals.filter(
            (item) => item.sessionId === sessionId && item.status === "pending",
          )
        : [],
    ),
  );
  if (!proposals.length) return null;
  return (
    <section className={styles.cards} aria-label="Proposals">
      {proposals.map((proposal) => (
        <ProposalCard key={proposal.id} proposal={proposal} />
      ))}
    </section>
  );
}

/** Owner: count of pending proposals on a session row. */
export function ProposalBadge({ sessionId }: { sessionId: string }) {
  const count = codeshareStore((state) =>
    state.role === "owner"
      ? state.proposals.filter(
          (item) => item.sessionId === sessionId && item.status === "pending",
        ).length
      : 0,
  );
  if (!count) return null;
  return (
    <span className={styles.badge} aria-label={`${count} proposals`}>
      {count}
    </span>
  );
}

/** Owner: share or stop sharing this session with guests. */
export function SessionShareToggle({ session }: { session: AgentSession }) {
  const share = codeshareStore((state) =>
    state.role === "owner" ? state.share : null,
  );
  if (!share || share.workspaceId !== session.workspaceId) return null;
  const shared = share.sharedSessions.includes(session.id);
  return (
    <Button
      size="sm"
      variant={shared ? "default" : "ghost"}
      aria-pressed={shared}
      onClick={() =>
        void codeshareStore
          .getState()
          .controller?.markSession(session.id, !shared)
          .catch(showError)
      }
    >
      {shared ? "Shared with guests" : "Share with guests"}
    </Button>
  );
}

function useSharingInfo(sessionId: string) {
  const host = codeshareStore((state) => state.controller?.host);
  const funded = codeshareStore((state) => state.fundedAccounts);
  const [info, setInfo] = useState<SharedSessionInfo | null>();
  useEffect(() => {
    if (!host) return;
    let live = true;
    void host
      .call("agents.getSession", { sessionId })
      .then((result) => {
        if (live) setInfo(result.sharing ?? null);
      })
      .catch(() => {
        if (live) setInfo(null);
      });
    return () => {
      live = false;
    };
  }, [host, sessionId, funded]);
  return info;
}

function money(value: number) {
  return `$${value.toFixed(2)}`;
}

function OwnProposals({ sessionId }: { sessionId: string }) {
  const proposals = codeshareStore(
    useShallow((state) =>
      state.proposals.filter((item) => item.sessionId === sessionId),
    ),
  );
  if (!proposals.length) return null;
  return (
    <ul className={styles.own} aria-label="Your proposals">
      {proposals.slice(-5).map((item) => (
        <li key={item.id} data-proposal-status={item.status}>
          <span className={styles.status}>{item.status}</span>
          <span className={styles.ownText}>{item.text}</span>
        </li>
      ))}
    </ul>
  );
}

/**
 * Guest: the composer for a shared session. Subscription-backed agents take proposals the
 * host approves; funded API accounts take direct sends within the budget.
 */
export function GuestComposer({
  session,
  context,
  clearContext,
}: {
  session: AgentSession;
  context: ContextItem[];
  clearContext(): void;
}) {
  const info = useSharingInfo(session.id);
  const host = codeshareStore((state) => state.hostName) ?? "The host";
  const canPropose = codeshareStore(
    (state) => !!state.me?.permissions?.propose,
  );
  const canDirect = codeshareStore(
    (state) => !!state.me?.permissions?.meteredDirect,
  );
  const [text, setText] = useState("");
  const [error, setError] = useState<string>();
  const [busy, setBusy] = useState(false);
  const funded =
    info?.adapterKind === "http-api" && info.funded && canDirect
      ? info.funded
      : null;
  const remaining = funded
    ? Math.max(0, funded.budgetUsd - funded.spentUsd)
    : 0;
  const allowed = funded ? remaining > 0 : canPropose;
  const submit = async () => {
    const controller = codeshareStore.getState().controller;
    const value = text.trim();
    if (!controller || !value || busy || !allowed) return;
    setBusy(true);
    setError(undefined);
    try {
      if (funded)
        await controller.host.call("agents.send", {
          sessionId: session.id,
          text: value,
          ...(context.length ? { context } : {}),
        });
      else
        await controller.host.call("agents.proposePrompt", {
          sessionId: session.id,
          text: value,
          ...(context.length ? { context } : {}),
        });
      setText("");
      clearContext();
    } catch (failure) {
      const problem = HostError.from(failure);
      setError(problem.message);
    } finally {
      setBusy(false);
    }
  };
  const label = funded ? "Send" : `Send to ${host} for approval`;
  return (
    <div className={styles.guest}>
      {!funded && <OwnProposals sessionId={session.id} />}
      <form
        className={styles.composer}
        onSubmit={(event) => {
          event.preventDefault();
          void submit();
        }}
      >
        <textarea
          aria-label={funded ? "Prompt" : "Prompt to propose"}
          placeholder={
            funded ? "Ask the agent" : `Write a prompt for ${host} to send`
          }
          value={text}
          disabled={!allowed}
          onChange={(event) => setText(event.target.value)}
          onKeyDown={(event) => {
            if (
              event.key === "Enter" &&
              !event.shiftKey &&
              !event.nativeEvent.isComposing
            ) {
              event.preventDefault();
              void submit();
            }
          }}
        />
        <div className={styles.row}>
          {funded ? (
            <small data-budget="">
              {remaining > 0
                ? `${money(remaining)} left of ${money(funded.budgetUsd)} on ${info?.adapterName ?? "this account"}`
                : `Budget used: ${money(funded.spentUsd)} of ${money(funded.budgetUsd)} on ${info?.adapterName ?? "this account"}`}
            </small>
          ) : (
            <small>
              {host}&apos;s agent runs on their computer. They approve each
              prompt you send.
            </small>
          )}
          <Button
            type="submit"
            size="sm"
            variant="primary"
            disabled={busy || !text.trim() || !allowed}
            data-tooltip={
              allowed
                ? undefined
                : funded
                  ? "The budget for this account is used up"
                  : `Needs the propose permission. ${host} can grant it.`
            }
          >
            {label}
          </Button>
        </div>
        {error && (
          <p className={styles.error} role="alert">
            {error}
          </p>
        )}
      </form>
    </div>
  );
}
