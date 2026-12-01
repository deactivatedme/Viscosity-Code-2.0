import { useSetting } from "../settings/settingsStore";
import { visibleAdapters } from "../agents/catalog";
import { Select } from "../../design/primitives/settingsControls";
import { useEffect, useState } from "react";
import { Button, TextInput } from "../../design/primitives/controls";
import { ModalFrame } from "../../design/primitives/Dialog";
import type { AgentEvent } from "../../protocol/generated/AgentEvent";
import { HostError } from "../../host/connection";
import { showToast } from "../../shell/toasts";
import { useAction } from "../../shell/useAction";
import { agentStore } from "../agents/AgentUI";
import type { AgentUI } from "../agents/AgentUI";
import { ON_TRUST, onTrust } from "../agents/sessionFacts";
import { confirmMetered, meteredRequest } from "../stack/metered";
import { gitPath } from "../git/status";
import styles from "./review.module.css";

type ReviewEvent = Extract<
  AgentEvent,
  { type: "reviewCompleted" | "reviewFailed" }
>;
export function ShadowReviewLauncher({
  ui,
  checkpoint,
  sequence,
  reportedChange,
  latest,
}: {
  ui: AgentUI;
  checkpoint: string;
  sequence: number;
  reportedChange: boolean;
  latest: boolean;
}) {
  const [changed, setChanged] = useState(false);
  const [open, setOpen] = useState(false);
  const selected = agentStore((state) => state.selected);
  useEffect(() => {
    if (!latest || reportedChange) return;
    let live = true;
    void ui.host
      .call("checkpoints.diff", { id: checkpoint, against: "working" })
      .then(({ files }) => {
        if (live) setChanged(files.length > 0);
      })
      .catch(() => {
        if (live) setChanged(false);
      });
    return () => {
      live = false;
    };
  }, [ui, checkpoint, reportedChange, latest]);
  const launch = useAction(
    `review.launch:${sequence}`,
    "Shadow Review",
    "Review",
    () => setOpen(true),
  );
  if (!selected || !(reportedChange || (latest && changed))) return null;
  return (
    <>
      <Button size="sm" variant="ghost" onClick={launch}>
        Shadow Review…
      </Button>
      {open && (
        <ReviewDialog
          ui={ui}
          source={selected.id}
          adapter={selected.adapterId}
          checkpoint={checkpoint}
          sequence={sequence}
          close={() => setOpen(false)}
        />
      )}
    </>
  );
}
function ReviewDialog({
  ui,
  source,
  adapter,
  checkpoint,
  sequence,
  close,
}: {
  ui: AgentUI;
  source: string;
  adapter: string;
  checkpoint: string;
  sequence: number;
  close(): void;
}) {
  const options = visibleAdapters(
    agentStore((state) => state.adapters),
    useSetting("agents.showCliIntegrations"),
  ).filter((item) => item.descriptor.id !== adapter && item.status.installed);
  const [reviewer, setReviewer] = useState(options[0]?.descriptor.id ?? "");
  const [model, setModel] = useState("");
  const [note, setNote] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const start = useAction(
    "review.start",
    "Start Shadow Review",
    "Review",
    async () => {
      if (!reviewer || busy) return;
      setBusy(true);
      setError("");
      try {
        const request = {
          sessionId: source,
          turnCheckpointId: checkpoint,
          reviewerAdapterId: reviewer,
          model: model.trim() || undefined,
          note: note.trim() || undefined,
          turnSeq: sequence,
        };
        let result;
        try {
          result = await ui.host.call("review.start", request);
        } catch (error) {
          const metered = meteredRequest(error);
          if (!metered) throw error;
          if (!(await confirmMetered(metered.message))) return;
          result = await ui.host.call("review.start", {
            ...request,
            confirmMetered: true,
          });
        }
        showToast("Shadow review started.", {
          action: {
            label: "Open Review Conversation",
            run: () => ui.select(result.reviewSessionId),
          },
        });
        close();
      } catch (error) {
        setError(HostError.from(error).message);
      } finally {
        setBusy(false);
      }
    },
    !reviewer || busy,
  );
  return (
    <ModalFrame label="Shadow Review" cancel={close}>
      <form
        className={styles.form}
        onSubmit={(event) => {
          event.preventDefault();
          start();
        }}
      >
        <h2>Shadow Review</h2>
        <p>The reviewer receives the original request and working-tree diff.</p>
        <div className={styles.field}>
          <span>Reviewer</span>
          <Select
            label="Reviewer"
            value={reviewer}
            placeholder="No other installed adapters"
            disabled={!options.length}
            options={options.map(({ descriptor }) => descriptor.id)}
            format={(id) =>
              options.find(({ descriptor }) => descriptor.id === id)?.descriptor
                .name ?? id
            }
            onChange={setReviewer}
          />
          {onTrust(
            options.find(({ descriptor }) => descriptor.id === reviewer)
              ?.descriptor,
          ) && <small>{ON_TRUST}</small>}
        </div>
        <label>
          Model
          <TextInput
            value={model}
            placeholder="Default model"
            onChange={(event) => setModel(event.target.value)}
          />
        </label>
        <label>
          Focus note
          <textarea
            value={note}
            onChange={(event) => setNote(event.target.value)}
          />
        </label>
        {error && <p role="alert">{error}</p>}
        <div className={styles.actions}>
          <Button onClick={close}>Cancel</Button>
          <Button variant="primary" disabled={!reviewer || busy} type="submit">
            Start Review
          </Button>
        </div>
      </form>
    </ModalFrame>
  );
}

export function ShadowReviewCard({
  ui,
  event,
  eventKey,
  prepare,
}: {
  ui: AgentUI;
  event: ReviewEvent;
  eventKey: string;
  prepare(text: string): void;
}) {
  const source = agentStore((state) => state.selected?.adapterId);
  const name =
    agentStore(
      (state) =>
        state.adapters.find(({ descriptor }) => descriptor.id === source)
          ?.descriptor.name,
    ) ??
    source ??
    "Original Agent";
  const open = useAction(
    `review.open:${eventKey}`,
    "Open Review Conversation",
    "Review",
    async () => {
      if (event.type === "reviewCompleted")
        await ui.select(event.reviewSessionId);
    },
  );
  const send = useAction(
    `review.send:${eventKey}`,
    `Send Findings to ${name}`,
    "Review",
    () => {
      if (event.type === "reviewCompleted")
        prepare(
          "Please address these review findings:\n\n" +
            event.findings
              .map(
                (finding) =>
                  `- ${finding.severity}: ${finding.file}:${finding.line} — ${finding.message}`,
              )
              .join("\n"),
        );
    },
  );
  return (
    <section className={styles.card} aria-label="Shadow Review result">
      <h3>Shadow Review</h3>
      {event.type === "reviewFailed" ? (
        <>
          <p role="alert">Review failed: {event.reason}</p>
          {event.rawAnswer && (
            <details>
              <summary>Raw answer</summary>
              <pre>{event.rawAnswer}</pre>
            </details>
          )}
        </>
      ) : (
        <>
          <p>
            {event.reviewerAdapterName} ·{" "}
            {event.verdict === "approve" ? "Approve" : "Request changes"}
          </p>
          {event.findings.length > 0 && (
            <table>
              <thead>
                <tr>
                  <th>Severity</th>
                  <th>File</th>
                  <th>Finding</th>
                </tr>
              </thead>
              <tbody>
                {event.findings.map((finding, index) => (
                  <Finding
                    key={index}
                    ui={ui}
                    code={`${eventKey}:${index}`}
                    finding={finding}
                  />
                ))}
              </tbody>
            </table>
          )}
          <div className={styles.actions}>
            <Button size="sm" onClick={open}>
              Open Review Conversation
            </Button>
            {event.findings.length > 0 && (
              <Button size="sm" onClick={send}>
                Send Findings to {name}
              </Button>
            )}
          </div>
        </>
      )}
    </section>
  );
}
function Finding({
  ui,
  code,
  finding,
}: {
  ui: AgentUI;
  code: string;
  finding: Extract<
    ReviewEvent,
    { type: "reviewCompleted" }
  >["findings"][number];
}) {
  const file = useAction(
    `review.finding:${code}`,
    "Open Review Finding",
    "Review",
    () =>
      ui.editor.revealMatch(
        gitPath(ui.editor.workspace.rootPath, finding.file),
        finding.line,
        1,
        1,
        true,
      ),
  );
  return (
    <tr>
      <td data-severity={finding.severity}>{finding.severity}</td>
      <td>
        <Button size="sm" onClick={file}>
          {finding.file}:{finding.line}
        </Button>
      </td>
      <td>{finding.message}</td>
    </tr>
  );
}
