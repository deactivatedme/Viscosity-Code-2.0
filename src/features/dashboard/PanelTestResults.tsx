import { useEffect, useState } from "react";
import type { HostConnection } from "../../host/connection";
import type { AgentOverviewRow } from "../../protocol/generated/AgentOverviewRow";
import { runCommand } from "../../shell/commands";
import { showError } from "../../shell/toasts";
import { dashboardStore } from "./DashboardData";
import { TestResults } from "./TestResults";

/**
 * The bottom panel's test results: the validation runs the host recorded for this
 * workspace's active and recent agents (`agents.overview` for this workspace, first 200
 * rows), read again when the host reports a change. Choosing one shows its agent in the
 * Agents Dashboard.
 */
export function PanelTestResults({
  host,
  workspaceId,
}: {
  host: HostConnection;
  workspaceId: string;
}) {
  const [rows, setRows] = useState<AgentOverviewRow[]>();
  useEffect(() => {
    let live = true;
    let timer: ReturnType<typeof setTimeout> | undefined;
    // One read at a time, so an older answer never replaces a newer one; a failed read
    // is reported once and the next one still runs.
    let queue: Promise<unknown> = Promise.resolve();
    const load = () => {
      const read = queue.then(async () => {
        const overview = await host.call("agents.overview", {
          limit: 200,
          workspaceId,
        });
        // A host from before the workspace filter answers for every workspace.
        if (live)
          setRows(
            overview.rows.filter((row) => row.workspaceId === workspaceId),
          );
      });
      queue = read.catch(showError);
    };
    const later = () => {
      clearTimeout(timer);
      timer = setTimeout(load, 250);
    };
    load();
    const stops = [
      host.on("agents.overviewChanged", later),
      host.on("host.eventsLost", later),
    ];
    return () => {
      live = false;
      clearTimeout(timer);
      stops.forEach((stop) => stop());
    };
  }, [host, workspaceId]);
  if (!rows) return <p>Loading test results…</p>;
  return (
    <TestResults
      rows={rows}
      select={(id) => {
        dashboardStore.setState({ selected: id });
        void runCommand("dashboard.open");
      }}
    />
  );
}
