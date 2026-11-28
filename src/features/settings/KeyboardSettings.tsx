import { contributedBindings, extensions } from "../extensions/contributions";
import { ShareButton } from "../share/ShareButton";
import { useEffect, useMemo, useState } from "react";
import { Button, TextInput } from "../../design/primitives/controls";
import { listCommands } from "../../shell/commands";
import { setContext } from "../../shell/contexts";
import {
  eventChord,
  formatChord,
  isMac,
  bindingsForLayout,
} from "../../shell/keybindings";
import {
  bindingConflicts,
  mergeBindings,
} from "../../shell/keybindingOverrides";
import { showError } from "../../shell/toasts";
import { getSetting, setSetting, useSetting } from "./settingsStore";
import styles from "./settings.module.css";

export function KeyboardSettings() {
  const overrides = useSetting("keybindings.overrides");
  const installed = extensions((state) => state.manifests);
  const layout = useSetting("layout.mode");
  const [query, setQuery] = useState("");
  const [recording, setRecording] = useState<string>();
  const [live, setLive] = useState("");
  const [recorded, setRecorded] = useState<{ id: string; chord: string }>();
  const commands = useMemo(() => {
    void installed;
    return listCommands()
      .filter((command) => !command.hidden)
      .sort((a, b) =>
        `${a.category}: ${a.title}`.localeCompare(`${b.category}: ${b.title}`),
      );
  }, [installed]);
  const effective = useMemo(
    () =>
      mergeBindings(
        bindingsForLayout(layout),
        overrides,
        contributedBindings(installed),
      ),
    [layout, overrides, installed],
  );

  async function change(id: string, chord?: string | null) {
    const updated = { ...getSetting("keybindings.overrides") };
    if (chord === undefined) delete updated[id];
    else updated[id] = chord;
    await setSetting("keybindings.overrides", updated);
  }

  useEffect(() => {
    if (!recording) return;
    setContext("recordingKeybinding", true);
    function capture(event: KeyboardEvent) {
      if (event.repeat || event.isComposing) return;
      event.preventDefault();
      event.stopImmediatePropagation();
      if (event.key === "Escape") {
        setRecording(undefined);
        setLive("");
        return;
      }
      const chord = eventChord(event);
      if (["Alt", "Control", "Meta", "Shift", "AltGraph"].includes(event.key)) {
        setLive(formatChord(chord.split("+").slice(0, -1).join("+")));
        return;
      }
      if (!recording) return;
      setLive("");
      setRecording(undefined);
      setRecorded({ id: recording, chord });
      void change(recording, chord).catch(showError);
    }
    window.addEventListener("keydown", capture, true);
    return () => {
      setContext("recordingKeybinding", false);
      window.removeEventListener("keydown", capture, true);
    };
  }, [recording]);

  return (
    <div className={styles.keys}>
      <ShareButton
        label="Share my overrides"
        item={() => ({
          kind: "keybindings",
          name: "My overrides",
          data: overrides,
        })}
      />

      <TextInput
        placeholder="Filter keyboard shortcuts"
        aria-label="Filter keyboard shortcuts"
        value={query}
        onChange={(event) => setQuery(event.target.value)}
      />
      <table>
        <thead>
          <tr>
            <th>Command</th>
            <th>Keybinding</th>
            <th>Source</th>
            <th>
              <span className={styles.visuallyHidden}>Actions</span>
            </th>
          </tr>
        </thead>
        <tbody>
          {commands
            .filter(({ category, title, id }) =>
              `${category}: ${title} ${id}`
                .toLowerCase()
                .includes(query.toLowerCase()),
            )
            .map((command) => {
              const bindings = effective.filter(({ id }) => id === command.id);
              const custom = Object.hasOwn(overrides, command.id);
              const chord =
                recording === command.id
                  ? live
                  : recorded?.id === command.id
                    ? recorded.chord
                    : overrides[command.id];
              const conflicts = chord
                ? bindingConflicts(effective, command.id, chord, isMac())
                : [];
              const conflictTitles = conflicts.flatMap((id) => {
                const match = commands.find((item) => item.id === id);
                return match ? [`${match.category}: ${match.title}`] : [];
              });
              return (
                <tr key={command.id}>
                  <td>
                    <div>
                      {command.category}: {command.title}
                    </div>
                    {!!conflictTitles.length && (
                      <small className={styles.conflict}>
                        Also bound to: {conflictTitles.join(", ")}
                      </small>
                    )}
                  </td>
                  <td>
                    <kbd>
                      {recording === command.id
                        ? live || "Press a chord…"
                        : bindings
                            .map(({ chord }) => formatChord(chord))
                            .join(", ") || "—"}
                    </kbd>
                  </td>
                  <td>{custom ? "User" : bindings.length ? "Default" : "—"}</td>
                  <td>
                    <div className={styles.keyActions}>
                      <Button
                        size="sm"
                        variant="ghost"
                        onClick={() => {
                          setLive("");
                          setRecording(command.id);
                        }}
                      >
                        Record
                      </Button>
                      <Button
                        size="sm"
                        variant="ghost"
                        disabled={!bindings.length}
                        onClick={() => {
                          setRecorded(undefined);
                          void change(command.id, null).catch(showError);
                        }}
                      >
                        Remove
                      </Button>
                      <Button
                        size="sm"
                        variant="ghost"
                        disabled={!custom}
                        onClick={() => {
                          setRecorded(undefined);
                          void change(command.id).catch(showError);
                        }}
                      >
                        Reset
                      </Button>
                    </div>
                  </td>
                </tr>
              );
            })}
        </tbody>
      </table>
    </div>
  );
}
