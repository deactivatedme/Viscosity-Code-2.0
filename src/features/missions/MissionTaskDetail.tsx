import { useEffect, useState } from "react";
import { Button } from "../../design/primitives/controls";
import { ModalFrame } from "../../design/primitives/Dialog";
import { HostError } from "../../host/connection";
import type { GitDiffRefs } from "../../protocol/generated/GitDiffRefs";
import type { Mission } from "../../protocol/generated/Mission";
import type { MissionTask } from "../../protocol/generated/MissionTask";
import type { MissionEntry } from "../../protocol/generated/MissionEntry";
import type { MissionPassport } from "../../protocol/generated/MissionPassport";
import { showError } from "../../shell/toasts";
import { MarkdownContent } from "../editor/MarkdownPreview";
import { gitPath } from "../git/status";
import { MissionButton, useMissionCommand } from "./commandButton";
import type { MissionUI } from "./MissionUI";
import { statusLabel } from "./model";
import styles from "./missions.module.css";

export function MissionTaskDetail({
  ui,
  mission,
  task,
  log,
}: {
  ui: MissionUI;
  mission: Mission;
  task: MissionTask;
  log: MissionEntry[];
}) {
  const [diff, setDiff] = useState<GitDiffRefs>();
  const [passport, setPassport] = useState<MissionPassport>();
  const [raw, setRaw] = useState(false);
  const [feedback, setFeedback] = useState<string>();
  const [error, setError] = useState("");
  const root = ui.editor.workspace.rootPath;
  const passportSeq = log.findLast(
    (entry) => entry.taskKey === task.key && entry.kind === "passport",
  )?.seq;
  const id = mission.id + "." + task.key;
  const params = { missionId: mission.id, key: task.key };
  async function reject() {
    if (!feedback?.trim()) return;
    try {
      await ui.host.call("missions.rejectTask", { ...params, feedback });
      setFeedback(undefined);
    } catch (error) {
      setError(HostError.from(error).message);
    }
  }
  const submit = useMissionCommand(
    id + ".feedback.send",
    "Request Changes",
    reject,
    !feedback?.trim(),
  );

  useEffect(() => {
    if (!task.baseSha || !task.commitSha) return;
    let live = true;
    void ui.host
      .call("git.diffRefs", { root, base: task.baseSha, head: task.commitSha })
      .then((result) => {
        if (live) setDiff(result);
      })
      .catch(showError);
    return () => {
      live = false;
    };
  }, [root, task.baseSha, task.commitSha, ui]);
  useEffect(() => {
    let live = true;
    void ui.host
      .call("missions.passport", { missionId: mission.id, key: task.key })
      .then((p) => {
        if (live) setPassport(p);
      })
      .catch((error: unknown) => {
        if (live && HostError.from(error).code !== "not_found")
          showError(error);
      });
    return () => {
      live = false;
    };
  }, [mission.id, task.key, ui, passportSeq]);

  function openDiff(path: string, original?: string | null, line?: number) {
    if (task.baseSha && task.commitSha) {
      ui.editor.openRefDiff({
        root,
        path,
        original: original ?? path,
        base: task.baseSha,
        head: task.commitSha,
        line,
      });
    } else if (line) {
      ui.editor.revealMatch(gitPath(root, path), line, 1, 1, true);
    }
  }
  return (
    <section className={styles.section} aria-label="Selected task detail">
      <header className={styles.sectionHeader}>
        <div>
          <code>{task.key}</code>
          <h2>{task.title}</h2>
        </div>
        <span
          data-status={task.status}
          data-attention={task.waitingForPermission}
          className={styles.pill}
        >
          {statusLabel(task.status)}
        </span>
      </header>
      <p>{task.description}</p>
      {task.dependsOn.length > 0 && (
        <p className={styles.muted}>Depends on {task.dependsOn.join(", ")}</p>
      )}
      {task.error && (
        <p role="alert" className={styles.error}>
          {task.error}
        </p>
      )}
      {task.waitingForPermission && (
        <p className={styles.notice}>
          Waiting for permission in the agent conversation.
        </p>
      )}
      {task.conflicts.length > 0 && (
        <section>
          <h3>Conflicting files</h3>
          <ul>
            {task.conflicts.map((file) => (
              <li key={file}>{file}</li>
            ))}
          </ul>
          <p>Retry rebuilds this task on the latest integration branch.</p>
        </section>
      )}
      <div className={styles.actions}>
        {task.sessionId && (
          <MissionButton
            command={id + ".conversation"}
            label="Open Conversation"
            action={() => ui.conversation(task)}
          />
        )}
        {task.reviewSessionId && (
          <MissionButton
            command={id + ".review"}
            label="Open Review Conversation"
            action={() => ui.conversation(task, true)}
          />
        )}
        {task.status === "awaiting_merge_approval" && (
          <>
            <MissionButton
              command={id + ".approve"}
              label="Approve Merge"
              variant="primary"
              disabled={mission.status === "paused"}
              action={async () => {
                await ui.host.call("missions.approveMerge", params);
              }}
            />
            <MissionButton
              command={id + ".reject"}
              label="Request Changes…"
              disabled={mission.status === "paused"}
              action={() => {
                setError("");
                setFeedback("");
              }}
            />
          </>
        )}
        {["failed", "conflict", "interrupted"].includes(task.status) &&
          !mission.finishAction && (
            <MissionButton
              command={id + ".retry"}
              label="Retry"
              action={async () => {
                await ui.host.call("missions.retryTask", params);
              }}
            />
          )}
      </div>
      <div className={styles.detailGrid}>
        <section>
          <h3>Changed files</h3>
          {diff?.files.map(({ path, origPath, status }) => (
            <MissionButton
              key={path}
              command={id + ".diff." + path}
              label={path}
              variant="ghost"
              size="sm"
              action={() => openDiff(path, origPath)}
            >
              <code>{status}</code> {path}
            </MissionButton>
          ))}
          {task.commitSha && !diff?.files.length && (
            <p className={styles.muted}>No changed files to show.</p>
          )}
        </section>
        {task.validation && (
          <section>
            <h3>Validation</h3>
            <p>
              <code>
                {task.validation.command
                  .map((word) => JSON.stringify(word))
                  .join(" ")}
              </code>
            </p>
            <p>
              {task.validation.timedOut
                ? "Timed out"
                : `Exit ${task.validation.exitCode ?? "unavailable"}`}{" "}
              · {task.validation.durationMs} ms
            </p>
            {task.validation.outputTail && (
              <pre>{task.validation.outputTail}</pre>
            )}
          </section>
        )}
        {task.review && (
          <section>
            <h3>Review</h3>
            <p>{statusLabel(task.review.verdict)}</p>
            {task.review.findings.length > 0 && (
              <table className={styles.findings}>
                <thead>
                  <tr>
                    <th>Severity</th>
                    <th>Location</th>
                    <th>Finding</th>
                  </tr>
                </thead>
                <tbody>
                  {task.review.findings.map((item, index) => (
                    <tr key={index}>
                      <td>{item.severity}</td>
                      <td>
                        <MissionButton
                          command={id + ".finding." + index}
                          label={`${item.file}:${item.line}`}
                          variant="ghost"
                          size="sm"
                          action={() => openDiff(item.file, null, item.line)}
                        />
                      </td>
                      <td>{item.message}</td>
                    </tr>
                  ))}
                </tbody>
              </table>
            )}
          </section>
        )}
      </div>
      {passport && (
        <details className={styles.disclosure}>
          <summary>Context Passport</summary>
          <div className={styles.actions}>
            <MissionButton
              command={id + ".passport.raw"}
              label={raw ? "Render Markdown" : "Raw JSON"}
              action={() => setRaw(!raw)}
            />
            <MissionButton
              command={id + ".passport.copy"}
              label="Copy"
              action={() =>
                navigator.clipboard.writeText(
                  raw
                    ? JSON.stringify(passport.passport, null, 2)
                    : passport.markdown,
                )
              }
            />
          </div>
          {raw ? (
            <pre>{JSON.stringify(passport.passport, null, 2)}</pre>
          ) : (
            <MarkdownContent
              host={ui.host}
              root={root}
              path={gitPath(root, "passport.md")}
              label="Rendered passport"
              content={passport.markdown}
              open={(path) => ui.editor.open(path)}
            />
          )}
        </details>
      )}
      <details className={styles.disclosure}>
        <summary>Step timeline</summary>
        <ol className={styles.log}>
          {log
            .filter((entry) => entry.taskKey === task.key)
            .map((entry) => (
              <li key={entry.seq}>
                <time>{new Date(entry.ts).toLocaleTimeString()}</time>
                <span>{entry.message}</span>
              </li>
            ))}
        </ol>
      </details>
      {feedback !== undefined && (
        <ModalFrame
          label="Request Changes"
          cancel={() => setFeedback(undefined)}
        >
          <form
            className={styles.modal}
            onSubmit={(event) => {
              event.preventDefault();
              submit();
            }}
          >
            <h2>Request Changes</h2>
            <textarea
              aria-label="Feedback"
              data-initial-focus=""
              rows={5}
              value={feedback}
              onChange={(event) => setFeedback(event.target.value)}
            />
            {error && (
              <p role="alert" className={styles.error}>
                {error}
              </p>
            )}
            <Button type="submit" variant="primary" disabled={!feedback.trim()}>
              Request Changes
            </Button>
          </form>
        </ModalFrame>
      )}
    </section>
  );
}
