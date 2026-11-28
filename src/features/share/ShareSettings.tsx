import { useEffect, useState } from "react";
import { Button } from "../../design/primitives/controls";
import type { HostConnection } from "../../host/connection";
import type { CrewRecord } from "../../protocol/generated/CrewRecord";
import { runCommand } from "../../shell/commands";
import { showError } from "../../shell/toasts";
import { builtinThemeCount, themeLibrary } from "../settings/themeLibrary";
import { useSetting } from "../settings/settingsStore";
import { customVoices } from "../voice/strings";
import { stackStore } from "../stack/StackUI";
import { exportCrew } from "./model";
import type { Item } from "./model";
import { ShareButton } from "./ShareButton";
import styles from "./share.module.css";

export function ShareSettings({ host }: { host: HostConnection }) {
  const themes = themeLibrary(useSetting("appearance.customThemes")).slice(
    builtinThemeCount,
  );
  const voices = customVoices(useSetting("appearance.customVoices"));
  const overrides = useSetting("keybindings.overrides");
  const accounts = stackStore((state) => state.accounts);
  const [crews, setCrews] = useState<CrewRecord[]>([]);
  const [selected, setSelected] = useState<string[]>([]);
  useEffect(() => {
    let live = true;
    void host
      .call("crews.list", {})
      .then(({ crews }) => {
        if (live) setCrews(crews);
      })
      .catch(showError);
    return () => {
      live = false;
    };
  }, [host]);
  const options = [
    ...themes.map((theme) => ({
      id: "theme:" + theme.id,
      name: theme.name,
      kind: "theme",
      value: (): Item => ({ kind: "theme", name: theme.name, data: theme }),
    })),
    ...voices.map((voice) => ({
      id: "voice:" + voice.id,
      name: voice.name,
      kind: "voice",
      value: (): Item => ({ kind: "voice", name: voice.name, data: voice }),
    })),
    ...crews.map((crew) => ({
      id: "crew:" + crew.id,
      name: crew.name,
      kind: "crew",
      value: (): Item => ({
        kind: "crew",
        name: crew.name,
        data: exportCrew(crew.crew, accounts),
      }),
    })),
    ...(Object.keys(overrides).length
      ? [
          {
            id: "keys",
            name: "Keybinding overrides",
            kind: "keybindings",
            value: (): Item => ({
              kind: "keybindings",
              name: "My overrides",
              data: overrides,
            }),
          },
        ]
      : []),
  ];
  const chosen = options.filter((item) => selected.includes(item.id));
  return (
    <section className={styles.section} aria-label="Share pack">
      <div className={styles.actions}>
        <Button onClick={() => void runCommand("share.import")}>
          Import Share Code…
        </Button>
        <ShareButton
          label="Copy Pack Share Code"
          disabled={chosen.length === 0}
          item={() => ({
            kind: "pack",
            name: "Viscosity Pack",
            data: { items: chosen.map((item) => item.value()) },
          })}
        />
      </div>
      <h2>Build a share pack</h2>
      {!options.length && (
        <p>No custom themes, voices, crews or overrides to share.</p>
      )}
      {options.map((item) => (
        <label key={item.id}>
          <input
            type="checkbox"
            checked={selected.includes(item.id)}
            disabled={chosen.length >= 20 && !selected.includes(item.id)}
            onChange={(event) =>
              setSelected((old) =>
                event.target.checked
                  ? [...old, item.id]
                  : old.filter((id) => id !== item.id),
              )
            }
          />
          {item.name} <small>· {item.kind}</small>
        </label>
      ))}
    </section>
  );
}
