import {
  contributed,
  contributionId,
  extensions,
} from "../extensions/contributions";
import { resolveThemeId } from "./appearance";
import { ShareButton } from "../share/ShareButton";
import { runCommand } from "../../shell/commands";
import { useMemo, useState } from "react";
import { Button } from "../../design/primitives/controls";
import { confirm, ModalFrame } from "../../design/primitives/Dialog";
import type { Theme } from "../../design/theme";
import { HostError } from "../../host/connection";
import type { HostConnection } from "../../host/connection";
import type { JsonValue } from "../../protocol/generated/serde_json/JsonValue";
import { showError, showToast } from "../../shell/toasts";
import { joinPath } from "../explorer/paths";
import { getSetting, setSetting, useSetting } from "./settingsStore";
import type { Scope } from "./settingsStore";
import {
  builtinThemeCount,
  parseThemeImport,
  themeLibrary,
} from "./themeLibrary";
import styles from "./settings.module.css";

function jsonTheme(theme: Theme): JsonValue {
  return { ...theme };
}

export function ThemeSettings({
  host,
  root,
  open,
  scope,
}: {
  host: HostConnection;
  root?: string;
  open(path: string): void;
  scope: Scope;
}) {
  const active = useSetting("appearance.theme");
  const stored = useSetting("appearance.customThemes");
  const [importing, setImporting] = useState(false);
  const [source, setSource] = useState("");
  const [error, setError] = useState<string>();
  const [busy, setBusy] = useState(false);
  const manifests = extensions((state) => state.manifests);
  const own = useMemo(() => themeLibrary(stored), [stored]);
  const custom = own.slice(builtinThemeCount);
  const extra = contributed(manifests, "themes").filter(
    ({ item }) => !own.some(({ id }) => contributionId(item) === id),
  );
  const themes = extra.length
    ? themeLibrary([...stored, ...extra.map(({ item }) => item)])
    : own;
  const attribution = new Map(
    extra.map(({ extension, item }) => [contributionId(item), extension.name]),
  );
  const selected =
    themes.find(
      ({ id }) =>
        id ===
        resolveThemeId(
          active,
          typeof matchMedia === "function" &&
            matchMedia("(prefers-color-scheme: dark)").matches,
        ),
    ) ?? themes[0];

  async function importTheme() {
    if (busy) return;
    setBusy(true);
    setError(undefined);
    try {
      const { theme, replacing } = parseThemeImport(source, custom);
      if (
        replacing &&
        (await confirm({
          title: `Replace ${theme.name}?`,
          body: "A custom theme already uses this ID.",
          cancelId: "cancel",
          actions: [
            { id: "replace", label: "Replace", variant: "primary" },
            { id: "cancel", label: "Cancel" },
          ],
        })) !== "replace"
      )
        return;
      const next = replacing
        ? custom.map((item) => (item.id === theme.id ? theme : item))
        : [...custom, theme];
      await setSetting("appearance.customThemes", next.map(jsonTheme));
      await setSetting("appearance.theme", theme.id, scope);
      setImporting(false);
    } catch (error) {
      setError(HostError.from(error).message);
    } finally {
      setBusy(false);
    }
  }

  async function remove(theme: Theme) {
    if (
      (await confirm({
        title: `Delete ${theme.name}?`,
        body: null,
        cancelId: "cancel",
        actions: [
          { id: "delete", label: "Delete", variant: "primary" },
          { id: "cancel", label: "Cancel" },
        ],
      })) !== "delete"
    )
      return;
    if (getSetting("appearance.theme") === theme.id)
      await setSetting("appearance.theme", "ink", scope);
    await setSetting(
      "appearance.customThemes",
      custom.filter(({ id }) => id !== theme.id).map(jsonTheme),
    );
  }

  async function exportTheme() {
    const content = JSON.stringify(selected, null, 2) + "\n";
    if (!root) {
      if (!navigator.clipboard) throw new Error("Clipboard is unavailable");
      await navigator.clipboard.writeText(content);
      showToast("Theme JSON copied to the clipboard");
      return;
    }
    if (!/^[a-z0-9][a-z0-9_-]*$/i.test(selected.id))
      throw new Error("Theme ID cannot be used as a file name");
    const path = joinPath(
      root,
      `${selected.id}.viscosity-theme.json`,
      root.startsWith("/") ? "/" : "\\",
    );
    let previous;
    try {
      previous = await host.call("fs.readFile", { path });
    } catch (error) {
      if (HostError.from(error).code !== "not_found") throw error;
    }
    if (previous) {
      if (
        (await confirm({
          title: `Overwrite ${selected.id}.viscosity-theme.json?`,
          body: null,
          cancelId: "cancel",
          actions: [
            { id: "overwrite", label: "Overwrite", variant: "primary" },
            { id: "cancel", label: "Cancel" },
          ],
        })) !== "overwrite"
      )
        return;
    } else {
      await host.call("fs.createFile", { path });
      previous = await host.call("fs.readFile", { path });
    }
    await host.call("fs.writeFile", {
      path,
      content,
      expectedHash: previous.hash,
    });
    open(path);
  }

  return (
    <div className={styles.themes}>
      <div className={styles.themeActions}>
        <Button
          onClick={() => {
            setSource("");
            setError(undefined);
            setImporting(true);
          }}
        >
          Import Theme…
        </Button>
        <Button onClick={() => void runCommand("themes.openStudio")}>
          Open Theme Studio
        </Button>
        <Button onClick={() => void exportTheme().catch(showError)}>
          Export Active Theme
        </Button>
      </div>
      <div role="radiogroup" aria-label="Color themes">
        <label className={styles.theme}>
          <input
            type="radio"
            name="appearance-theme"
            checked={active === "auto"}
            onChange={() =>
              void setSetting("appearance.theme", "auto", scope).catch(
                showError,
              )
            }
          />
          <span>Automatic (Clay / Clay Dark)</span>
        </label>
        {themes.map((theme, index) => (
          <div className={styles.theme} key={theme.id}>
            <label>
              <input
                type="radio"
                name="appearance-theme"
                checked={active === theme.id}
                onChange={() =>
                  void setSetting("appearance.theme", theme.id, scope).catch(
                    showError,
                  )
                }
              />
              <span>{theme.name}</span>
              <small>
                {theme.type}
                {attribution.has(theme.id)
                  ? ` · ${attribution.get(theme.id)}`
                  : ""}
              </small>
            </label>
            <div className={styles.swatches} aria-hidden="true">
              {["bg-0", "bg-2", "fg-0", "accent", "err"].map((key) => (
                <span
                  key={key}
                  style={{ backgroundColor: theme.colors[key] }}
                />
              ))}
            </div>
            <ShareButton
              item={() => ({ kind: "theme", name: theme.name, data: theme })}
            />
            {index >= builtinThemeCount && !attribution.has(theme.id) && (
              <Button
                size="sm"
                variant="ghost"
                aria-label={`Delete ${theme.name}`}
                onClick={() => void remove(theme).catch(showError)}
              >
                Delete
              </Button>
            )}
          </div>
        ))}
      </div>
      {importing && (
        <ModalFrame
          label="Import Theme"
          cancel={() => {
            if (!busy) setImporting(false);
          }}
        >
          <form
            className={styles.import}
            onSubmit={(event) => {
              event.preventDefault();
              void importTheme();
            }}
          >
            <h2>Import Theme</h2>
            <textarea
              aria-label="Theme JSON"
              data-initial-focus=""
              rows={10}
              value={source}
              onChange={(event) => setSource(event.target.value)}
            />
            {error && (
              <p role="alert" className={styles.error}>
                {error}
              </p>
            )}
            <div className={styles.themeActions}>
              <Button disabled={busy} onClick={() => setImporting(false)}>
                Cancel
              </Button>
              <Button disabled={busy} variant="primary" type="submit">
                Import
              </Button>
            </div>
          </form>
        </ModalFrame>
      )}
    </div>
  );
}
