import { useEffect, useState } from "react";
import { confirm } from "../../design/primitives/Dialog";
import { Button } from "../../design/primitives/controls";
import type { HostConnection } from "../../host/connection";
import { showError, showToast } from "../../shell/toasts";
import { useAction } from "../../shell/useAction";
import { workspaceStore } from "../workspace/workspaceStore";
import styles from "./settings.module.css";

export function PrivacySettings({ host }: { host: HostConnection }) {
  const [directory, setDirectory] = useState<string>();
  const workspace = workspaceStore((state) => state.workspace);
  useEffect(() => {
    let current = true;
    void host
      .call("host.hello", {})
      .then(({ dataDir }) => {
        if (current) setDirectory(dataDir ?? "Unavailable");
      })
      .catch(showError);
    return () => {
      current = false;
    };
  }, [host]);

  function action(
    method: "usage.clear" | "agents.deleteAllSessions" | "workspace.forgetAll",
    title: string,
    description: string,
  ) {
    return async () => {
      if (
        (await confirm({
          title: title + "?",
          body: description,
          actions: [
            { id: "cancel", label: "Cancel" },
            { id: "delete", label: title, variant: "primary" },
          ],
          cancelId: "cancel",
        })) !== "delete"
      )
        return;
      await host.call(method, { confirm: true });
      showToast(
        title === "Clear Usage Data"
          ? "Usage data cleared."
          : title === "Delete All Agent Sessions"
            ? "Agent sessions deleted."
            : "Recent workspaces cleared.",
      );
    };
  }
  const usage =
    "Permanently deletes usage history and reported limit snapshots for all workspaces.";
  const sessions =
    "Permanently deletes every stored agent session, its messages, and tool events. Usage history and exported files are kept.";
  const recent =
    "Permanently forgets all workspaces, including their settings, saved layout, recovery buffers, agent sessions, and missions. Project files, Git worktrees, exports, and usage history are kept.";
  const clearUsage = useAction(
    "privacy.clearUsage",
    "Clear Usage Data…",
    "Privacy",
    action("usage.clear", "Clear Usage Data", usage),
  );
  const deleteSessions = useAction(
    "privacy.deleteSessions",
    "Delete All Agent Sessions…",
    "Privacy",
    action("agents.deleteAllSessions", "Delete All Agent Sessions", sessions),
  );
  const clearRecent = useAction(
    "privacy.clearRecent",
    "Clear Recent Workspaces…",
    "Privacy",
    action("workspace.forgetAll", "Clear Recent Workspaces", recent),
    !!workspace,
  );
  return (
    <section aria-label="Delete Data">
      <h2>Delete Data</h2>
      <p>
        Data directory <code>{directory ?? "Unavailable"}</code>
      </p>
      <div className={styles.row}>
        <p>{usage}</p>
        <Button onClick={clearUsage}>Clear Usage Data…</Button>
      </div>
      <div className={styles.row}>
        <p>{sessions}</p>
        <Button onClick={deleteSessions}>Delete All Agent Sessions…</Button>
      </div>
      <div className={styles.row}>
        <p>
          {recent}
          {workspace && " Close the current workspace before clearing."}
        </p>
        <Button disabled={!!workspace} onClick={clearRecent}>
          Clear Recent Workspaces…
        </Button>
      </div>
    </section>
  );
}
