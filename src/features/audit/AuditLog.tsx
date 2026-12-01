import { useEffect, useState } from "react";
import { Button, TextInput } from "../../design/primitives/controls";
import { VirtualList } from "../../design/primitives/VirtualList";
import type { HostConnection } from "../../host/connection";
import type { AuditEntry } from "../../protocol/generated/AuditEntry";
import type { AuditQuery } from "../../protocol/generated/AuditQuery";
import type { AuditRetention } from "../../protocol/generated/AuditRetention";
import type { EditorSession } from "../editor/EditorSession";
import { showError, showToast } from "../../shell/toasts";
import { useAction } from "../../shell/useAction";
import {
  actionGroups,
  actionLabel,
  actorLabel,
  dayStart,
  decisionLabel,
  summary,
} from "./model";
import styles from "./audit.module.css";

const actors = [
  ["", "All actors"],
  ["user", "User"],
  ["host", "Host"],
  ["guest", "Guests"],
] as const;

function time(ts: string) {
  return new Date(ts).toLocaleString([], {
    year: "numeric",
    month: "short",
    day: "numeric",
    hour: "2-digit",
    minute: "2-digit",
    second: "2-digit",
  });
}

/** Every decision the host recorded: filterable, paged newest first, exportable. */
export function AuditLog({ editor }: { editor: EditorSession }) {
  const host = editor.connection;
  const [groups, setGroups] = useState<string[]>([]);
  const [actor, setActor] = useState("");
  const [text, setText] = useState("");
  const [from, setFrom] = useState("");
  const [to, setTo] = useState("");
  const [entries, setEntries] = useState<AuditEntry[]>([]);
  const [hasMore, setMore] = useState(false);
  const [active, setActive] = useState(-1);
  const [retention, setRetention] = useState<AuditRetention>();
  const [generation, setGeneration] = useState(0);
  const query: AuditQuery = {
    actions: groups.flatMap((group) => actionGroups[group] ?? []),
    actor: actor || undefined,
    text: text.trim() || undefined,
    from: dayStart(from),
    to: dayStart(to, 1),
  };
  const key = JSON.stringify(query);
  useEffect(() => {
    let live = true;
    const timer = setTimeout(() => {
      void Promise.all([
        host.call("audit.query", JSON.parse(key) as AuditQuery),
        host.call("audit.retention", {}),
      ])
        .then(([result, kept]) => {
          if (!live) return;
          setEntries(result.entries);
          setMore(result.hasMore);
          setActive(-1);
          setRetention(kept);
        })
        .catch(showError);
    }, 80);
    return () => {
      live = false;
      clearTimeout(timer);
    };
  }, [host, key, generation]);
  useEffect(() => {
    const refresh = () => setGeneration((value) => value + 1);
    const stops = [
      host.on("agents.event", ({ event }) => {
        if (event.type === "permissionResolved") refresh();
      }),
      host.on("missions.log", refresh),
      host.on("host.eventsLost", refresh),
    ];
    return () => stops.forEach((stop) => stop());
  }, [host]);
  const more = useAction(
    "audit.more",
    "Load Older Audit Entries",
    "Audit Log",
    async () => {
      const last = entries.at(-1);
      if (!last) return;
      const result = await host.call("audit.query", {
        ...query,
        beforeId: last.id,
      });
      setEntries((prior) => [...prior, ...result.entries]);
      setMore(result.hasMore);
    },
    !hasMore,
  );
  const refresh = useAction(
    "audit.refresh",
    "Refresh Audit Log",
    "Audit Log",
    () => setGeneration((value) => value + 1),
  );
  const exportLog = useAction(
    "audit.export",
    "Export Audit Log",
    "Audit Log",
    async () => {
      const { content, count, truncated } = await host.call(
        "audit.export",
        query,
      );
      // A download, never a file in the workspace: the log covers every workspace,
      // and a shared root is readable by Codeshare guests and agents.
      const stamp = new Date().toISOString().replace(/[:.]/g, "-");
      const url = URL.createObjectURL(
        new Blob([content], { type: "application/json" }),
      );
      const link = document.createElement("a");
      link.href = url;
      link.download = `audit-log-${stamp}.json`;
      link.click();
      setTimeout(() => URL.revokeObjectURL(url), 60_000);
      showToast(
        truncated
          ? `Downloaded the newest ${count} audit entries; narrow the filters to export older ones.`
          : `Downloaded ${count} audit entries.`,
      );
    },
  );
  const selected = active >= 0 ? entries[active] : undefined;
  return (
    <section className={styles.audit} aria-label="Audit Log">
      <h2>Audit Log</h2>
      <div className={styles.filters}>
        <TextInput
          aria-label="Search audit log"
          placeholder="Search audit log"
          value={text}
          onChange={(event) => setText(event.target.value)}
        />
        <label>
          From
          <TextInput
            type="date"
            aria-label="From date"
            value={from}
            onChange={(event) => setFrom(event.target.value)}
          />
        </label>
        <label>
          To
          <TextInput
            type="date"
            aria-label="To date"
            value={to}
            onChange={(event) => setTo(event.target.value)}
          />
        </label>
        <div role="group" aria-label="Actor" className={styles.toggles}>
          {actors.map(([value, label]) => (
            <Button
              key={value}
              size="sm"
              aria-pressed={actor === value}
              onClick={() => setActor(value)}
            >
              {label}
            </Button>
          ))}
        </div>
        <div role="group" aria-label="Kind" className={styles.toggles}>
          {Object.keys(actionGroups).map((group) => (
            <Button
              key={group}
              size="sm"
              aria-pressed={groups.includes(group)}
              onClick={() =>
                setGroups((prior) =>
                  prior.includes(group)
                    ? prior.filter((item) => item !== group)
                    : [...prior, group],
                )
              }
            >
              {group}
            </Button>
          ))}
        </div>
        <Button size="sm" onClick={refresh}>
          Refresh
        </Button>
        <Button size="sm" onClick={exportLog}>
          Export…
        </Button>
      </div>
      <p className={styles.muted} role="note">
        {retention
          ? `${retention.rows} entries stored${retention.oldest ? `, oldest ${time(retention.oldest)}` : ""}. Entries are kept for ${retention.retentionDays} days, at most ${retention.maxRows}; retention never goes below ${retention.minRetentionDays} days or ${retention.minRows} entries.`
          : "Retention: Unavailable"}
      </p>
      {!entries.length && (
        <p className={styles.muted}>No audit entries match.</p>
      )}
      <VirtualList
        items={entries}
        active={active}
        rowHeight={52}
        label="Audit entries"
        itemId={(index) => `audit-item-${index}`}
        onKeyDown={(event) => {
          const step =
            event.key === "ArrowDown" ? 1 : event.key === "ArrowUp" ? -1 : 0;
          if (!step) return;
          event.preventDefault();
          const next = active + step;
          if (next >= 0 && next < entries.length) setActive(next);
        }}
        render={(entry, index) => (
          <button
            type="button"
            role="treeitem"
            aria-selected={active === index}
            id={`audit-item-${index}`}
            tabIndex={-1}
            className={styles.row}
            data-decision={entry.decision}
            onClick={() => setActive(index)}
          >
            <time dateTime={entry.ts}>{time(entry.ts)}</time>
            <span>
              <strong>
                {actionLabel(entry.action)} · {decisionLabel(entry.decision)} ·{" "}
                {actorLabel(entry.actor)}
              </strong>
              <small>{summary(entry) || entry.subject}</small>
            </span>
          </button>
        )}
      />
      {hasMore && (
        <Button size="sm" onClick={more}>
          Load Older Entries
        </Button>
      )}
      {selected && (
        <pre className={styles.detail} aria-label="Audit entry detail">
          {JSON.stringify(
            {
              time: selected.ts,
              actor: selected.actor,
              action: selected.action,
              subject: selected.subject,
              decision: selected.decision,
              detail: selected.detail,
            },
            null,
            2,
          )}
        </pre>
      )}
    </section>
  );
}

/** The decisions recorded for one agent session, under its conversation header. */
export function SessionDecisions({
  host,
  sessionId,
}: {
  host: HostConnection;
  sessionId: string;
}) {
  const [entries, setEntries] = useState<AuditEntry[]>([]);
  const [generation, setGeneration] = useState(0);
  useEffect(() => {
    let live = true;
    host
      .call("audit.query", { sessionId, limit: 50 })
      .then((result) => {
        if (live) setEntries(result.entries);
      })
      .catch((error: unknown) => {
        if (live) showError(error);
      });
    return () => {
      live = false;
    };
  }, [host, sessionId, generation]);
  useEffect(
    () =>
      host.on("agents.event", ({ sessionId: id, event }) => {
        if (id === sessionId && event.type === "permissionResolved")
          setGeneration((value) => value + 1);
      }),
    [host, sessionId],
  );
  const decisions = entries.filter(
    (entry) => entry.action !== "agent.environment",
  );
  if (!decisions.length) return null;
  return (
    <details className={styles.session}>
      <summary>Decisions ({decisions.length})</summary>
      <ul aria-label="Session decisions">
        {decisions.map((entry) => (
          <li key={entry.id}>
            <time dateTime={entry.ts}>{time(entry.ts)}</time>{" "}
            {actionLabel(entry.action)} · {decisionLabel(entry.decision)} ·{" "}
            {actorLabel(entry.actor)}
            {summary(entry) && ` · ${summary(entry)}`}
          </li>
        ))}
      </ul>
    </details>
  );
}
