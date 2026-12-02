import { BookmarkPlus } from "lucide-react";
import { MemoryForm } from "../intelligence/Memory";
import { ShadowReviewCard, ShadowReviewLauncher } from "../review/ShadowReview";
import { agentStore } from "./AgentUI";
import { RestoreCheckpoint } from "../checkpoints/restore";
import { useAction } from "../../shell/useAction";
import { useEffect } from "react";
import {
  Check,
  CircleX,
  Copy,
  History,
  LoaderCircle,
  ShieldOff,
} from "lucide-react";
import { useLayoutEffect, useMemo, useRef, useState } from "react";
import { Button, IconButton } from "../../design/primitives/controls";
import type { AgentEventEnvelope } from "../../protocol/generated/AgentEventEnvelope";
import { showError, showToast } from "../../shell/toasts";
import { copyMarkdownText, MarkdownContent } from "../editor/MarkdownPreview";
import { displayAgentPath } from "./agentPaths";
import { useText } from "../voice/strings";
import type { AgentUI } from "./AgentUI";
import { conversation } from "./conversation";
import type { Item } from "./conversation";
import { ProposedByLabel } from "../codeshare/SharedSessions";
import styles from "./agents.module.css";

function token(value: number | null | undefined) {
  return value ?? "Unavailable";
}

function ToolCard({
  item,
  open,
  ongoing,
  root,
}: {
  item: Extract<Item, { kind: "tool" }>;
  open(path: string): void;
  ongoing: boolean;
  root: string;
}) {
  const status = item.finish?.status ?? (ongoing ? "running" : "interrupted");
  const Icon =
    status === "ok"
      ? Check
      : status === "denied"
        ? ShieldOff
        : status === "error" || status === "interrupted"
          ? CircleX
          : LoaderCircle;
  return (
    <details className={styles.tool}>
      <summary>
        <Icon
          size={14}
          className={status === "running" ? styles.running : undefined}
          data-tool-status={status}
          aria-label={status}
        />
        <b>{item.start?.name ?? item.id}</b>
        {item.start && (
          <code title={item.start.title}>
            {displayAgentPath(root, item.start.title)}
          </code>
        )}
        {item.duration !== undefined && <small>{item.duration} ms</small>}
      </summary>
      {item.start && <pre>{JSON.stringify(item.start.input, null, 2)}</pre>}
      {item.finish?.output && <pre>{item.finish.output}</pre>}
      {item.finish?.fileChanges.map(({ path, kind, patch }) => (
        <section key={path}>
          <Button
            variant="ghost"
            size="sm"
            title={path}
            onClick={() => open(path)}
          >
            {displayAgentPath(root, path)} · {kind}
          </Button>
          {patch ? (
            <pre aria-label="File patch">
              {patch.split("\n").map((line, index) => (
                <span
                  key={index}
                  className={
                    line.startsWith("+") && !line.startsWith("+++")
                      ? styles.add
                      : line.startsWith("-") && !line.startsWith("---")
                        ? styles.remove
                        : undefined
                  }
                >
                  {line}
                  {"\n"}
                </span>
              ))}
            </pre>
          ) : (
            <p>(no patch provided)</p>
          )}
        </section>
      ))}
    </details>
  );
}

function Permission({
  ui,
  item,
  open,
}: {
  ui: AgentUI;
  item: Extract<Item, { kind: "permission" }>;
  /** The turn that asked is still running, so an answer can reach the agent. */
  open: boolean;
}) {
  const heading = useText("agents.permission.title");
  const allow = useText("agents.permission.allow");
  const deny = useText("agents.permission.deny");
  return (
    <section className={styles.permission} aria-label={heading}>
      <strong>{heading}</strong>
      <span>
        {item.request.toolName} · <code>{item.request.title}</code>
      </span>
      <details>
        <summary>Input</summary>
        <pre>{JSON.stringify(item.request.input, null, 2)}</pre>
      </details>
      {item.decision ? (
        <small>
          {item.resolvedBy === "host"
            ? "Not answered: the host closed this request when its turn ended."
            : `Decision: ${item.decision}`}
        </small>
      ) : !open ? (
        <small>Not answered: the turn that asked has ended.</small>
      ) : (
        <div className={styles.actions}>
          {item.request.options?.length ? (
            item.request.options.map((option) => {
              const allow =
                option.kind === "allow_once" || option.kind === "allow_always";
              return (
                <Button
                  key={option.optionId}
                  size="sm"
                  variant={allow ? "primary" : "ghost"}
                  onClick={() =>
                    void ui
                      .respond(
                        item.request.requestId,
                        allow ? "allow" : "deny",
                        option.optionId,
                      )
                      .catch(showError)
                  }
                >
                  {option.name}
                </Button>
              );
            })
          ) : (
            <>
              <Button
                size="sm"
                variant="primary"
                onClick={() =>
                  void ui
                    .respond(item.request.requestId, "allow")
                    .catch(showError)
                }
              >
                {allow}
              </Button>
              <Button
                size="sm"
                onClick={() =>
                  void ui
                    .respond(item.request.requestId, "deny")
                    .catch(showError)
                }
              >
                {deny}
              </Button>
            </>
          )}
        </div>
      )}
    </section>
  );
}

/** Older events of the session that retention moved to its archive, and a way to open it. */
function ArchiveNote({
  ui,
  sessionId,
  count,
}: {
  ui: AgentUI;
  sessionId: string;
  count: number;
}) {
  const openArchive = useAction(
    "agents.openArchive",
    "Open Archived Agent Events",
    "Agents",
    async () => {
      const archive = await ui.editor.connection.call("agents.archive", {
        sessionId,
      });
      // A download, never a file in the workspace, like the audit export.
      const url = URL.createObjectURL(
        new Blob([archive.content], { type: "application/x-ndjson" }),
      );
      const link = document.createElement("a");
      link.href = url;
      link.download = `agent-session-${sessionId}-archive.jsonl`;
      link.click();
      setTimeout(() => URL.revokeObjectURL(url), 60_000);
      showToast(
        archive.truncated
          ? `Downloaded the oldest ${archive.count} archived events.`
          : `Downloaded ${archive.count} archived events.`,
      );
    },
  );
  return (
    <p className={styles.archived} role="note">
      {count === 1
        ? "1 older event is archived."
        : `${count.toLocaleString()} older events are archived.`}{" "}
      <Button size="sm" onClick={openArchive}>
        Open Archive
      </Button>
    </p>
  );
}

export function AgentConversation({
  ui,
  events,
  running,
  chat = false,
  acp,
  switchAgent,
  earlier,
  prepareReview,
}: {
  ui: AgentUI;
  events: AgentEventEnvelope[];
  running: boolean;
  chat?: boolean;
  acp: boolean;
  switchAgent?: () => Promise<void>;
  earlier(): Promise<unknown>;
  prepareReview(text: string): void;
}) {
  const items = useMemo(() => conversation(events), [events]);
  const [checkpoints, setCheckpoints] = useState<Record<string, string>>({});
  const [restore, setRestore] = useState<string>();
  const [suggestion, setSuggestion] = useState<string>();
  const sessionId = events[0]?.sessionId;
  const host = ui.editor.connection;
  useEffect(() => {
    if (!sessionId) return;
    let live = true;
    async function refresh() {
      if (!sessionId) return;
      const entries = await host.call("checkpoints.turns", { sessionId });
      if (live)
        setCheckpoints(
          Object.fromEntries(
            entries.map(({ seq, checkpointId }) => [String(seq), checkpointId]),
          ),
        );
    }
    void refresh().catch(showError);
    const stops = [
      host.on("checkpoints.changed", ({ workspaceId }) => {
        if (workspaceId === ui.editor.workspace.id)
          void refresh().catch(showError);
      }),
      host.on("host.eventsLost", () => void refresh().catch(showError)),
    ];
    return () => {
      live = false;
      stops.forEach((stop) => stop());
    };
  }, [host, sessionId, ui]);

  const [limit, setLimit] = useState(300);
  const focusSeq = agentStore((state) => state.focusSeq);
  const focusIndex =
    focusSeq == null
      ? -1
      : items.findIndex((item) => item.key === String(focusSeq));
  const visibleLimit =
    focusIndex < 0 ? limit : Math.max(limit, items.length - focusIndex);

  const [nearLatest, setNearLatest] = useState(true);
  const scroll = useRef<HTMLDivElement>(null);
  const stick = useRef(true);
  const working = useText("agents.working");
  const path =
    ui.editor.workspace.rootPath +
    (ui.editor.workspace.rootPath.startsWith("/") ? "/" : "\\") +
    "conversation.md";
  const first = events.find(({ seq }) => seq !== null)?.seq ?? 1;
  const latestUsage = items.findLast((item) => item.kind === "usage")?.key;
  const lastUser = items.findLast((item) => item.kind === "user");
  const turnStart = lastUser ? items.indexOf(lastUser) : -1;
  const currentItems = items.slice(turnStart + 1);
  const thought = currentItems.findLast((item) => item.kind === "thinking");
  function open(file: string) {
    const root = ui.editor.workspace.rootPath;
    const absolute =
      file.startsWith("/") ||
      /^[a-z]:[\\/]/i.test(file) ||
      file.startsWith("\\\\")
        ? file
        : root + (root.startsWith("/") ? "/" : "\\") + file;
    ui.editor.open(absolute);
  }
  useLayoutEffect(() => {
    if (stick.current && scroll.current)
      scroll.current.scrollTop = scroll.current.scrollHeight;
  }, [items, limit]);
  useLayoutEffect(() => {
    if (focusSeq == null) return;
    const target = scroll.current?.querySelector<HTMLElement>(
      `[data-agent-event="${focusSeq}"]`,
    );
    if (target) {
      stick.current = false;
      target.scrollIntoView({ block: "center" });
      target.focus({ preventScroll: true });
    }
  }, [focusSeq, items]);
  // The host has nothing stored before the event that was first when a page came back
  // empty (retention may have archived the rest). Once the window drops that event, the
  // dropped ones page back in again.
  const [start, setStart] = useState<{ sessionId?: string; first: number }>();
  const oldest = start?.sessionId === sessionId && start?.first === first;
  const more = items.length > limit || (first > 1 && !oldest);
  const paging = useRef(false);
  async function showEarlier() {
    if (paging.current) return;
    paging.current = true;
    try {
      const node = scroll.current;
      const height = node?.scrollHeight ?? 0;
      stick.current = false;
      ui.follow(false);
      // Loaded items not yet rendered come first: a fetch with the window full would drop
      // the newest, which are on screen.
      if (
        items.length <= limit &&
        first > 1 &&
        !oldest &&
        (await earlier()) === false
      )
        setStart({ sessionId, first });
      setLimit((previous) => previous + 300);
      requestAnimationFrame(() => {
        if (node) node.scrollTop += node.scrollHeight - height;
      });
    } finally {
      paging.current = false;
    }
  }
  const archived = agentStore((state) => state.selected?.archivedEvents ?? 0);
  return (
    <div
      ref={scroll}
      className={styles.conversation}
      role="region"
      aria-label="Conversation"
      onScroll={(event) => {
        const node = event.currentTarget;
        stick.current =
          node.scrollHeight - node.scrollTop - node.clientHeight < 48;
        ui.follow(stick.current);
        if (chat) setNearLatest(stick.current);
        // Scrolling back to the top loads the page before it.
        if (node.scrollTop < 48 && more) void showEarlier().catch(showError);
      }}
    >
      {archived > 0 && sessionId && (
        <ArchiveNote ui={ui} sessionId={sessionId} count={archived} />
      )}
      {more && (
        <Button size="sm" onClick={() => void showEarlier().catch(showError)}>
          Show earlier
        </Button>
      )}
      {suggestion !== undefined && (
        <MemoryForm
          editor={ui.editor}
          suggestion={suggestion}
          close={() => setSuggestion(undefined)}
        />
      )}
      {restore && (
        <RestoreCheckpoint
          session={ui.editor}
          id={restore}
          close={() => setRestore(undefined)}
        />
      )}
      {items.slice(-visibleLimit).map((item) => {
        switch (item.kind) {
          case "user":
            return (
              <div
                className={styles.user}
                data-restore={chat && !!checkpoints[item.key]}
                key={item.key}
                data-agent-event={item.key}
                tabIndex={chat ? 0 : -1}
              >
                <ProposedByLabel author={item.data.proposedBy} />
                {item.data.context.map((context, index) =>
                  context.kind === "projectMemory" ? (
                    <span
                      key={index}
                      className={styles.chip}
                      title={context.text}
                    >
                      Project memory ({context.itemIds.length} items)
                    </span>
                  ) : (
                    <span
                      className={styles.chip}
                      key={index}
                      title={context.path}
                    >
                      {displayAgentPath(
                        ui.editor.workspace.rootPath,
                        context.path,
                      )}
                      {context.kind === "selection"
                        ? `:${context.startLine}-${context.endLine}`
                        : ""}
                    </span>
                  ),
                )}
                <p>{item.data.text}</p>
                {checkpoints[item.key] && (
                  <RestoreMessage
                    id={checkpoints[item.key]}
                    sequence={item.key}
                    chat={chat}
                    open={setRestore}
                  />
                )}
              </div>
            );
          case "assistant":
            return (
              <section
                key={item.key}
                className={styles.assistant}
                data-agent-event={item.key}
                tabIndex={-1}
              >
                <IconButton
                  className={styles.copy}
                  size="sm"
                  label="Copy assistant message"
                  onClick={() =>
                    void copyMarkdownText(item.text).catch(showError)
                  }
                >
                  <Copy size={13} />
                </IconButton>
                {ui.editor.indexAvailable && (
                  <IconButton
                    size="sm"
                    className={styles.saveToMemory}
                    label="Save to Project Memory…"
                    onClick={(event) => {
                      const selected = window.getSelection();
                      const message =
                        event.currentTarget.closest("[data-agent-event]");
                      setSuggestion(
                        selected?.anchorNode &&
                          message?.contains(selected.anchorNode) &&
                          selected.toString().trim()
                          ? selected.toString()
                          : item.text,
                      );
                    }}
                  >
                    <BookmarkPlus size={13} />
                  </IconButton>
                )}
                <MarkdownContent
                  host={ui.host}
                  root={ui.editor.workspace.rootPath}
                  path={path}
                  content={item.text}
                  label="Assistant message"
                  open={open}
                  copyCode
                />
              </section>
            );
          case "thinking":
            return running && item === thought ? (
              <div className={styles.working} key={item.key}>
                {working}
                {item.text ? ` ${item.text}` : ""}
              </div>
            ) : null;
          case "tool":
            return (
              <div key={item.key} data-agent-event={item.key} tabIndex={-1}>
                <ToolCard
                  item={item}
                  open={open}
                  root={ui.editor.workspace.rootPath}
                  ongoing={running && currentItems.includes(item)}
                />
              </div>
            );
          case "permission":
            return (
              <div key={item.key} data-agent-event={item.key} tabIndex={-1}>
                <Permission
                  ui={ui}
                  item={item}
                  open={running && currentItems.includes(item)}
                />
              </div>
            );
          case "plan":
            return (
              <ul
                className={styles.plan}
                aria-label="Agent plan"
                key={item.key}
              >
                {item.entries.map(({ content, status }, index) => (
                  <li key={index}>
                    <span title={status.replace("_", " ")}>
                      {status === "completed"
                        ? "●"
                        : status === "in_progress"
                          ? "◐"
                          : "○"}
                    </span>
                    {content}
                  </li>
                ))}
              </ul>
            );
          case "usage": {
            const u = item.usage;
            const cache =
              u?.cacheReadTokens != null || u?.cacheWriteTokens != null
                ? (u.cacheReadTokens ?? 0) + (u.cacheWriteTokens ?? 0)
                : null;
            return (
              <div
                className={styles.muted}
                key={item.key}
                title={`${item.diagnostics} diagnostics`}
              >
                {acp && !u ? (
                  "Usage unavailable for this agent"
                ) : (
                  <>
                    in {token(u?.inputTokens)} · out {token(u?.outputTokens)} ·
                    cache {token(cache)} ·{" "}
                    {u?.costUsd == null
                      ? "Cost unavailable"
                      : `$${u.costUsd.toFixed(4)} ${(u.costProvenance ?? u.provenance) === "estimated" ? "estimated" : "reported by CLI"}`}
                  </>
                )}
                {item.complete.durationMs !== null &&
                  ` · ${item.complete.durationMs} ms`}
                {item.complete.stopReason === "cancelled" && " · Cancelled"}
                {item.turnSeq != null && checkpoints[String(item.turnSeq)] && (
                  <ShadowReviewLauncher
                    ui={ui}
                    checkpoint={checkpoints[String(item.turnSeq)]}
                    sequence={item.turnSeq}
                    reportedChange={item.fileChanges}
                    latest={!running && item.key === latestUsage}
                  />
                )}
              </div>
            );
          }
          case "review":
            return (
              <ShadowReviewCard
                key={item.key}
                eventKey={item.key}
                ui={ui}
                event={item.data}
                prepare={prepareReview}
              />
            );
          case "rate":
            return (
              <div className={styles.muted} key={item.key}>
                {item.data.window ?? "Usage"} limit: {item.data.status}
                {item.data.resetsAt !== null &&
                  `, resets ${new Date(item.data.resetsAt * 1000).toLocaleString()}`}
                {item.data.utilization !== null &&
                  ` · ${Math.round(item.data.utilization * 100)}%`}
              </div>
            );
          case "error":
            return (
              <div
                className={styles.error}
                key={item.key}
                data-agent-event={item.key}
                tabIndex={-1}
              >
                {item.data.message}
                {switchAgent &&
                  ["auth", "rate_limit", "unreachable"].includes(
                    item.data.code,
                  ) && (
                    <Button size="sm" onClick={() => void switchAgent()}>
                      Hand Off To…
                    </Button>
                  )}

                {item.data.recoverable && lastUser && (
                  <Button
                    size="sm"
                    onClick={() =>
                      void ui.send(lastUser.data.text, lastUser.data.context)
                    }
                  >
                    Retry
                  </Button>
                )}
              </div>
            );
        }
      })}
      {running && !thought && <div className={styles.working}>{working}</div>}
      {chat && running && !nearLatest && (
        <Button
          className={styles.jumpLatest}
          size="sm"
          onClick={() => {
            stick.current = true;
            setNearLatest(true);
            if (scroll.current)
              scroll.current.scrollTop = scroll.current.scrollHeight;
          }}
        >
          Jump to latest
        </Button>
      )}
    </div>
  );
}

function RestoreMessage({
  id,
  sequence,
  chat,
  open,
}: {
  id: string;
  sequence: string;
  chat: boolean;
  open(id: string): void;
}) {
  const restore = useAction(
    `checkpoints.beforeMessage:${sequence}`,
    "Restore Before This Message",
    "Checkpoints",
    () => open(id),
  );
  return chat ? (
    <IconButton
      className={styles.restoreMessage}
      label="Restore files to before this message…"
      size="sm"
      onClick={restore}
    >
      <History size={14} />
    </IconButton>
  ) : (
    <Button size="sm" onClick={restore}>
      Restore to before this message…
    </Button>
  );
}
