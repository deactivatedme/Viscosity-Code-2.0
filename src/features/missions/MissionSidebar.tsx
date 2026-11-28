import { useEffect, useRef } from "react";
import { Button } from "../../design/primitives/controls";
import { showMenu } from "../../design/primitives/Menu";
import type { Mission } from "../../protocol/generated/Mission";
import { registerCommand, runCommand } from "../../shell/commands";
import { showError } from "../../shell/toasts";
import { missionStore } from "./MissionUI";
import type { MissionUI } from "./MissionUI";
import { relativeTime, statusLabel } from "./model";
import styles from "./missions.module.css";

export function MissionSidebar({ ui }: { ui: MissionUI }) {
  const missions = missionStore((state) => state.missions);
  const target = useRef<Mission | undefined>(undefined);
  useEffect(() => {
    const a = registerCommand({
      id: "missions.row.open",
      category: "Missions",
      title: "Open",
      hidden: true,
      run: () => {
        if (target.current) ui.open(target.current.id);
      },
    });
    const b = registerCommand({
      id: "missions.row.delete",
      category: "Missions",
      title: "Delete",
      hidden: true,
      when: () =>
        !!target.current &&
        (target.current.finishAction !== null ||
          target.current.status === "cancelled"),
      run: () => {
        if (target.current) return ui.remove(target.current).catch(showError);
      },
    });
    return () => {
      a();
      b();
    };
  }, [ui]);
  return (
    <section aria-label="Missions view" className={styles.sidebar}>
      <header>
        <h2>Missions</h2>
        <Button
          size="sm"
          variant="primary"
          onClick={() => void runCommand("missions.new")}
        >
          New Mission
        </Button>
      </header>
      {missions.map((mission) => (
        <button
          key={mission.id}
          type="button"
          className={styles.sidebarRow}
          onClick={() => {
            target.current = mission;
            void runCommand("missions.row.open");
          }}
          onContextMenu={(event) => {
            event.preventDefault();
            event.currentTarget.focus();
            target.current = mission;
            showMenu({ x: event.clientX, y: event.clientY }, [
              { command: "missions.row.open" },
              { command: "missions.row.delete" },
            ]);
          }}
        >
          <span>{mission.title}</span>
          <small>
            {statusLabel(mission.status)} · {mission.merged}/{mission.total} ·{" "}
            {relativeTime(mission.updatedAt)}
          </small>
        </button>
      ))}
    </section>
  );
}
