import { useAction } from "../../shell/useAction";
import { useState } from "react";
import { Button } from "../../design/primitives/controls";
import { ModalFrame } from "../../design/primitives/Dialog";
import { runCommand } from "../../shell/commands";
import { showError, showToast } from "../../shell/toasts";
import type { AgentSession } from "../../protocol/generated/AgentSession";
import type { AgentEventEntry } from "../../protocol/generated/AgentEventEntry";
import type { AgentUI } from "../agents/AgentUI";
import { agentStore } from "../agents/AgentUI";
import { workspaceStore } from "../workspace/workspaceStore";
import { writeArtifact } from "../exports/workspaceFile";
import { generateReplay } from "./generator";
import styles from "../share/share.module.css";

export function ReplayDialog({
  session,
  ui,
  close,
}: {
  session: AgentSession;
  ui: AgentUI;
  close(): void;
}) {
  const [redact, setRedact] = useState(true);
  const [saving, setSaving] = useState(false);
  async function save() {
    if (saving) return;
    setSaving(true);
    try {
      const events: AgentEventEntry[] = [];
      let sequence = 0;
      for (;;) {
        const page = await ui.host.call("agents.getSession", {
          sessionId: session.id,
          afterSeq: sequence,
          limit: 1000,
        });
        events.push(...page.events);
        if (page.events.length < 1000) break;
        sequence = page.events.at(-1)?.seq ?? sequence;
      }
      const adapter =
        agentStore
          .getState()
          .adapters.find(
            ({ descriptor }) => descriptor.id === session.adapterId,
          )?.descriptor.name ?? session.adapterId;
      const { html, redactions } = generateReplay(
        {
          title: session.title,
          agent: adapter,
          model: session.model,
          date: session.createdAt,
          events,
        },
        redact,
      );
      const file = `agent-replay-${session.id.slice(0, 8)}.html`;
      const path = await writeArtifact(
        ui.host,
        ui.editor.workspace.rootPath,
        file,
        new TextEncoder().encode(html),
      );
      if (!path) return;
      showToast(`Saved ${path} · ${redactions} redactions`, {
        action: {
          label: "Reveal in Explorer",
          run: () => {
            void runCommand("view.showExplorer");
            workspaceStore.setState({ selectedPath: path });
          },
        },
      });
      close();
    } catch (error) {
      showError(error);
    } finally {
      setSaving(false);
    }
  }
  const exportHtml = useAction(
    "agents.replay.save",
    "Export HTML",
    "Agents",
    save,
    saving,
  );
  return (
    <ModalFrame
      label="Export Replay"
      cancel={() => {
        if (!saving) close();
      }}
    >
      <form
        className={styles.form}
        onSubmit={(event) => {
          event.preventDefault();
          exportHtml();
        }}
      >
        <h2>Export Replay</h2>
        <p>
          A replay contains this conversation, tool inputs and outputs, file
          paths, and diffs. Review it before sharing.
        </p>
        <label>
          <input
            type="checkbox"
            checked={redact}
            onChange={(event) => setRedact(event.target.checked)}
          />{" "}
          Redact likely secrets
        </label>
        <div className={styles.actions}>
          <Button disabled={saving} onClick={close}>
            Cancel
          </Button>
          <Button disabled={saving} type="submit" variant="primary">
            Export HTML
          </Button>
        </div>
      </form>
    </ModalFrame>
  );
}
