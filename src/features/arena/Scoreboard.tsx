import { useEffect, useState } from "react";
import type { ArenaScore } from "../../protocol/generated/ArenaScore";
import type { EditorSession } from "../editor/EditorSession";
import { showError } from "../../shell/toasts";
import styles from "./arena.module.css";

export function Scoreboard({ editor }: { editor: EditorSession }) {
  const [scores, setScores] = useState<ArenaScore[]>();
  const host = editor.connection;
  useEffect(() => {
    let live = true;
    const refresh = async () => {
      const scores = await host.call("arena.scoreboard", {});
      if (live) setScores(scores);
    };
    void refresh().catch(showError);
    const stop = host.on(
      "arena.changed",
      () => void refresh().catch(showError),
    );
    return () => {
      live = false;
      stop();
    };
  }, [host]);
  return (
    <section className={styles.view} aria-label="Arena Scoreboard">
      <h2>Arena Scoreboard</h2>
      <p>Counts from your own Arena runs. Picks are your choices.</p>
      {scores?.length === 0 && <p>No Arena results yet.</p>}
      {!!scores?.length && (
        <table>
          <thead>
            <tr>
              <th>Adapter</th>
              <th>Model</th>
              <th>Arenas entered</th>
              <th>Completed</th>
              <th>Validation passed</th>
              <th>Picked</th>
              <th>Median duration</th>
            </tr>
          </thead>
          <tbody>
            {scores.map((score) => (
              <tr key={`${score.adapterId}:${score.model}`}>
                <th>{score.adapterName}</th>
                <td>{score.model ?? "Unavailable"}</td>
                <td>{score.arenasEntered}</td>
                <td>{score.completed}</td>
                <td>
                  {score.validationPassed} / {score.validationRuns}
                </td>
                <td>{score.picked}</td>
                <td>
                  {score.medianDurationMs === null
                    ? "Unavailable"
                    : `${(score.medianDurationMs / 1000).toFixed(1)} s`}
                </td>
              </tr>
            ))}
          </tbody>
        </table>
      )}
    </section>
  );
}
