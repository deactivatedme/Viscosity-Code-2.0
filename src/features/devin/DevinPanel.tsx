import { useCallback, useEffect, useState } from "react";
import { Button, TextInput } from "../../design/primitives/controls";
import { ModalFrame } from "../../design/primitives/Dialog";
import { Select } from "../../design/primitives/settingsControls";
import type { DevinSession } from "../../protocol/generated/DevinSession";
import { runCommand } from "../../shell/commands";
import { showError } from "../../shell/toasts";
import { useAction } from "../../shell/useAction";
import { CapabilityList } from "../agents/SessionDetails";
import { openWebUrl } from "../editor/openWebUrl";
import { githubStore } from "../github/GithubSession";
import stack from "../stack/stack.module.css";
import { devinStore } from "./DevinUI";
import type { DevinUI } from "./DevinUI";
import {
  acuText,
  ended,
  isGithubIssue,
  issuePrompt,
  reportedAcus,
  reportedStatus,
  sessionTitle,
  statusText,
  timeText,
  unavailable,
  webLink,
} from "./model";
import styles from "./devin.module.css";

/** A link the vendor reported: opened only when it is https, otherwise shown as text. */
function WebLink({
  ui,
  url,
  label,
  scope,
}: {
  ui: DevinUI;
  url: string;
  label: string;
  /** Where the link is shown: the same URL in the list and in the detail are two commands. */
  scope: string;
}) {
  const open = useAction(
    `devin.link.${scope}.${url}`,
    `Open ${label}`,
    "Devin",
    () => openWebUrl(ui.host, url),
  );
  return webLink(url) ? (
    <button type="button" className={styles.link} title={url} onClick={open}>
      {label}
    </button>
  ) : (
    <span title="Not an https link">{url}</span>
  );
}
function PullRequests({
  ui,
  session,
  scope,
}: {
  ui: DevinUI;
  session: DevinSession;
  scope: string;
}) {
  if (!session.pullRequests.length) return <>None reported</>;
  return (
    <ul className={styles.pulls}>
      {session.pullRequests.map(({ url, state }) => (
        <li key={url}>
          <WebLink
            ui={ui}
            url={url}
            scope={scope}
            label={url.replace(/^https:\/\/github\.com\//, "")}
          />
          {state && <span className={stack.tag}>{state}</span>}
        </li>
      ))}
    </ul>
  );
}

function Row({ ui, session }: { ui: DevinUI; session: DevinSession }) {
  const key = `${session.accountId}.${session.sessionId}`;
  const title = sessionTitle(session);
  const open = useAction(`devin.open.${key}`, `Open ${title}`, "Devin", () =>
    ui.open(session),
  );
  const pinned = !!session.id;
  const pin = useAction(
    `devin.pin.${key}`,
    pinned ? `Stop following ${title}` : `Follow ${title}`,
    "Devin",
    () => ui.pin(session, !pinned),
  );
  return (
    <tr>
      <td>
        <button type="button" className={styles.link} onClick={open}>
          {title}
        </button>
        <small>{session.sessionId}</small>
      </td>
      <td>
        {statusText(session)}
        {session.lifecycle && <small>Devin: {reportedStatus(session)}</small>}
      </td>
      <td>{timeText(session.createdAt)}</td>
      <td>{timeText(session.updatedAt)}</td>
      <td>
        <PullRequests ui={ui} session={session} scope={`row.${key}`} />
      </td>
      <td>{acuText(session)}</td>
      <td>
        <Button size="sm" onClick={pin} aria-pressed={pinned}>
          {pinned ? "Following" : "Follow"}
        </Button>
      </td>
    </tr>
  );
}

function Detail({ ui, session }: { ui: DevinUI; session: DevinSession }) {
  const { messages, messageCursor, detailError } = devinStore();
  const [text, setText] = useState("");
  const [busy, setBusy] = useState(false);
  const over = ended(session);
  const send = useAction(
    "devin.session.send",
    "Send Message to Devin",
    "Devin",
    useCallback(async () => {
      setBusy(true);
      try {
        await ui.send(text);
        setText("");
      } finally {
        setBusy(false);
      }
    }, [ui, text]),
    busy || !text.trim(),
  );
  const terminate = useAction(
    "devin.session.terminate",
    "Terminate Devin Session…",
    "Devin",
    useCallback(() => ui.terminate(), [ui]),
    over,
  );
  const close = useAction(
    "devin.session.close",
    "Close Devin Session Details",
    "Devin",
    useCallback(() => ui.close(), [ui]),
  );
  const more = useAction(
    "devin.session.moreMessages",
    "Load More Devin Messages",
    "Devin",
    useCallback(() => ui.messages("more"), [ui]),
    !messageCursor,
  );
  return (
    <section
      className={stack.section}
      aria-label={`Devin session ${sessionTitle(session)}`}
    >
      <header>
        <h2>{sessionTitle(session)}</h2>
        <div className={stack.actions}>
          <WebLink
            ui={ui}
            url={session.url}
            label="Open in Devin"
            scope="detail"
          />
          <Button size="sm" onClick={terminate} disabled={over}>
            Terminate…
          </Button>
          <Button size="sm" onClick={close}>
            Close
          </Button>
        </div>
      </header>
      <dl className={styles.facts} aria-label="Devin session details">
        <div>
          <dt>Status</dt>
          <dd>{statusText(session)}</dd>
        </div>
        <div>
          <dt>Reported by Devin</dt>
          <dd>{reportedStatus(session)}</dd>
        </div>
        <div>
          <dt>Execution environment</dt>
          <dd>{session.environment}</dd>
        </div>
        <div>
          <dt>Created</dt>
          <dd>{timeText(session.createdAt)}</dd>
        </div>
        <div>
          <dt>Last update</dt>
          <dd>{timeText(session.updatedAt)}</dd>
        </div>
        <div>
          <dt>ACUs consumed</dt>
          <dd>
            {acuText(session)}
            {session.acusProvenance && ` (${session.acusProvenance} by Devin)`}
          </dd>
        </div>
        <div>
          <dt>Pull requests</dt>
          <dd>
            <PullRequests ui={ui} session={session} scope="detail" />
          </dd>
        </div>
        <div>
          <dt>Followed by this host</dt>
          <dd>
            {session.id
              ? `Yes · last asked ${timeText(session.polledAt)}`
              : "No · shown as last read"}
          </dd>
        </div>
      </dl>
      {session.pollError && (
        <p role="status" className={stack.warn}>
          The last status request failed: {session.pollError}
        </p>
      )}
      {session.prompt && (
        <details>
          <summary>Prompt sent from this app</summary>
          <pre className={styles.pre}>{session.prompt}</pre>
        </details>
      )}
      <h3>Structured output</h3>
      {session.structuredOutput == null ? (
        <p className={stack.muted}>None reported</p>
      ) : (
        <pre className={styles.pre} aria-label="Structured output">
          {JSON.stringify(session.structuredOutput, null, 2)}
        </pre>
      )}
      <h3>Messages</h3>
      {detailError && (
        <p role="alert" className={stack.error}>
          {detailError}
        </p>
      )}
      <ol className={styles.timeline} aria-label="Devin messages">
        {messages.map((item) => (
          <li key={item.eventId} data-source={item.source}>
            <small>
              {item.source === "devin"
                ? "Devin"
                : item.source === "user"
                  ? "User"
                  : item.source}{" "}
              · {timeText(item.createdAt)}
            </small>
            <p>{item.message}</p>
          </li>
        ))}
      </ol>
      {!messages.length && !detailError && (
        <p className={stack.muted}>No messages reported</p>
      )}
      {messageCursor && (
        <Button size="sm" onClick={more}>
          Load More Messages
        </Button>
      )}
      <form
        className={styles.composer}
        onSubmit={(event) => {
          event.preventDefault();
          send();
        }}
      >
        <textarea
          aria-label="Message to Devin"
          placeholder="Message Devin. A suspended session resumes when it receives a message."
          rows={3}
          value={text}
          onChange={(event) => setText(event.target.value)}
        />
        <Button type="submit" variant="primary" disabled={busy || !text.trim()}>
          Send
        </Button>
      </form>
    </section>
  );
}

function NewSession({ ui, close }: { ui: DevinUI; close(): void }) {
  const { accounts, accountId } = devinStore();
  const [account, setAccount] = useState(accountId ?? accounts[0]?.id ?? "");
  const [issue, setIssue] = useState("");
  const [title, setTitle] = useState("");
  const [prompt, setPrompt] = useState("");
  const [limit, setLimit] = useState("");
  const [error, setError] = useState("");
  const [busy, setBusy] = useState(false);
  const issueUrl = issue.trim();
  const github = githubStore((state) => state.session);
  const acus = limit.trim() ? Number(limit) : undefined;
  // Title and body through the user's gh, shown in the prompt for editing before anything is sent.
  const loadIssue = useAction(
    "devin.session.loadIssue",
    "Fill the Devin Prompt from the GitHub Issue",
    "Devin",
    useCallback(async () => {
      if (!github) return;
      setError("");
      try {
        const found = await github.issue(issueUrl);
        setTitle((current) => current || found.title);
        setPrompt(
          `${issuePrompt(issueUrl)}\n\n#${found.number} ${found.title}\n\n${found.body}`.trim(),
        );
      } catch (error) {
        setError(error instanceof Error ? error.message : String(error));
      }
    }, [github, issueUrl]),
    !github || !isGithubIssue(issueUrl),
  );
  const invalid = !account
    ? "Choose a Devin account."
    : issueUrl && !isGithubIssue(issueUrl)
      ? "Enter a GitHub issue URL like https://github.com/owner/repository/issues/123."
      : !prompt.trim()
        ? "Enter the prompt for Devin."
        : issueUrl && !prompt.includes(issueUrl)
          ? "The prompt must contain the issue URL."
          : acus !== undefined && !(Number.isFinite(acus) && acus > 0)
            ? "The ACU limit must be a positive number."
            : undefined;
  const start = useAction(
    "devin.session.start",
    "Start Devin Session",
    "Devin",
    useCallback(async () => {
      setBusy(true);
      setError("");
      try {
        if (
          await ui.create({
            accountId: account,
            prompt,
            title: title.trim() || undefined,
            issueUrl: issueUrl || undefined,
            maxAcuLimit: acus,
          })
        )
          close();
      } catch (error) {
        setError(error instanceof Error ? error.message : String(error));
      } finally {
        setBusy(false);
      }
    }, [ui, account, prompt, title, issueUrl, acus, close]),
    !!invalid || busy,
  );
  return (
    <ModalFrame label="New Devin Session" cancel={close}>
      <form
        className={stack.form}
        onSubmit={(event) => {
          event.preventDefault();
          start();
        }}
      >
        <h2>New Devin Session</h2>
        <div>
          <span>Account</span>
          <Select
            label="Devin account"
            value={account}
            options={accounts.map(({ id }) => id)}
            format={(id) =>
              accounts.find((item) => item.id === id)?.alias ?? id
            }
            onChange={setAccount}
          />
        </div>
        <label>
          GitHub issue URL (optional)
          <TextInput
            data-initial-focus=""
            aria-label="GitHub issue URL"
            type="url"
            placeholder="https://github.com/owner/repository/issues/123"
            value={issue}
            onChange={(event) => {
              const next = event.target.value;
              // The offered prompt follows the URL until the user writes their own.
              if (
                isGithubIssue(next.trim()) &&
                (!prompt.trim() || prompt === issuePrompt(issueUrl))
              )
                setPrompt(issuePrompt(next.trim()));
              setIssue(next);
            }}
          />
        </label>
        {github && (
          <div>
            <Button
              type="button"
              disabled={!isGithubIssue(issueUrl)}
              onClick={loadIssue}
            >
              Fill Prompt from Issue
            </Button>
            <span className={stack.muted}>
              Reads the issue's title and body with your GitHub CLI.
            </span>
          </div>
        )}
        <p className={stack.warn}>
          Devin needs its own access to the repository, set up in Devin (its
          GitHub connection). This app does not grant Devin access to GitHub.
        </p>
        <label>
          Title (optional)
          <TextInput
            aria-label="Session title"
            value={title}
            onChange={(event) => setTitle(event.target.value)}
          />
        </label>
        <label>
          Prompt sent to Devin
          <textarea
            className={styles.prompt}
            aria-label="Prompt sent to Devin"
            rows={6}
            value={prompt}
            onChange={(event) => setPrompt(event.target.value)}
          />
        </label>
        <p className={stack.muted}>
          This text is sent to Devin exactly as shown. The work runs in Devin's
          cloud, not on this machine.
        </p>
        <label>
          ACU limit for this session (optional)
          <TextInput
            aria-label="ACU limit"
            inputMode="decimal"
            value={limit}
            onChange={(event) => setLimit(event.target.value)}
          />
        </label>
        {invalid && (prompt || issue) && (
          <p className={stack.error}>{invalid}</p>
        )}
        {error && (
          <p role="alert" className={stack.error}>
            {error}
          </p>
        )}
        <div className={stack.actions}>
          <Button onClick={close}>Cancel</Button>
          <Button type="submit" variant="primary" disabled={!!invalid || busy}>
            Review and Start…
          </Button>
        </div>
      </form>
    </ModalFrame>
  );
}

/** Devin cloud sessions: the vendor's list, one session's detail, and starting a session. */
export function DevinPanel() {
  const {
    ui,
    info,
    accounts,
    accountId,
    tracked,
    sessions,
    cursor,
    loading,
    listError,
    detail,
  } = devinStore();
  const [creating, setCreating] = useState(false);
  useEffect(() => {
    if (accountId) void ui?.list().catch(showError);
  }, [ui, accountId]);
  const none = !accounts.length;
  const create = useAction(
    "devin.newSession",
    "New Devin Session…",
    "Devin",
    useCallback(() => setCreating(true), []),
    none,
  );
  const refresh = useAction(
    "devin.refresh",
    "Refresh Devin Sessions",
    "Devin",
    useCallback(() => ui?.refresh(), [ui]),
    none,
  );
  const more = useAction(
    "devin.loadMore",
    "Load More Devin Sessions",
    "Devin",
    useCallback(() => ui?.list(true), [ui]),
    !cursor || loading,
  );
  const selectAccount = useAction(
    "devin.addAccount",
    "Add a Devin Account",
    "Devin",
    useCallback(() => runCommand("view.showStack"), []),
  );
  if (!ui) return null;
  const account = accounts.find(({ id }) => id === accountId);
  return (
    <div className={stack.content} role="region" aria-label="Devin cloud">
      <h1>Devin Cloud</h1>
      <p className={stack.muted}>
        Sessions run in Devin's cloud, not on this machine. Their state is read
        from Devin's API by asking again every few seconds; Devin offers no live
        stream.
      </p>
      {none ? (
        <section className={stack.section}>
          <p>
            No Devin API account. Add one under API accounts with the provider
            Devin, its API key and organisation ID.
          </p>
          <Button onClick={selectAccount}>Open Subscription Stack</Button>
        </section>
      ) : (
        <>
          <section className={stack.section} aria-label="Devin sessions">
            <header>
              <h2>Sessions</h2>
              <div className={stack.actions}>
                {accounts.length > 1 && (
                  <Select
                    label="Devin account"
                    value={accountId ?? ""}
                    options={accounts.map(({ id }) => id)}
                    format={(id) =>
                      accounts.find((item) => item.id === id)?.alias ?? id
                    }
                    onChange={(id) =>
                      void ui.selectAccount(id).catch(showError)
                    }
                  />
                )}
                <Button size="sm" onClick={refresh}>
                  Refresh
                </Button>
                <Button size="sm" variant="primary" onClick={create}>
                  New Session…
                </Button>
              </div>
            </header>
            <p className={stack.muted}>
              Account: {account?.alias ?? unavailable} · ACUs consumed by
              followed sessions: {reportedAcus(tracked)}
              {reportedAcus(tracked) !== unavailable &&
                " (reported by Devin)"}{" "}
              · Remaining quota: {unavailable} (Devin's API reports none)
            </p>
            {listError && (
              <p role="alert" className={stack.error}>
                {listError}
              </p>
            )}
            <div className={stack.tableScroll}>
              <table aria-label="Devin sessions">
                <thead>
                  <tr>
                    <th>Session</th>
                    <th>Status</th>
                    <th>Created</th>
                    <th>Last update</th>
                    <th>Pull requests</th>
                    <th>ACUs</th>
                    <th>Follow</th>
                  </tr>
                </thead>
                <tbody>
                  {sessions.map((session) => (
                    <Row key={session.sessionId} ui={ui} session={session} />
                  ))}
                </tbody>
              </table>
            </div>
            {!sessions.length && !listError && (
              <p className={stack.muted}>
                {loading ? "Asking Devin…" : "Devin lists no sessions."}
              </p>
            )}
            {cursor && (
              <Button size="sm" onClick={more} disabled={loading}>
                Load More
              </Button>
            )}
          </section>
          {detail && <Detail ui={ui} session={detail} />}
        </>
      )}
      <details>
        <summary>What this integration can do</summary>
        <p className={stack.muted}>
          Integration kind: {info?.kind ?? unavailable}. Runs in:{" "}
          {info?.environment ?? unavailable}.
        </p>
        <CapabilityList manifest={info?.manifest} />
      </details>
      {creating && <NewSession ui={ui} close={() => setCreating(false)} />}
    </div>
  );
}
