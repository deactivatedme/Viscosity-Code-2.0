import { useEffect, useState } from "react";
import { Button, TextInput } from "../../design/primitives/controls";
import { confirm, ModalFrame } from "../../design/primitives/Dialog";
import { Switch } from "../../design/primitives/settingsControls";
import { parseTheme } from "../../design/theme";
import { HostError, type HostConnection } from "../../host/connection";
import type { ExtensionInspection } from "../../protocol/generated/ExtensionInspection";
import type { ExtensionInstalled } from "../../protocol/generated/ExtensionInstalled";
import type { ExtensionManifest } from "../../protocol/generated/ExtensionManifest";
import { listCommands } from "../../shell/commands";
import {
  bindingConflicts,
  mergeBindings,
} from "../../shell/keybindingOverrides";
import { bindingsForLayout, isMac } from "../../shell/keybindings";
import { showError, showToast } from "../../shell/toasts";
import { getSetting } from "../settings/settingsStore";
import { parseVoice } from "../voice/strings";
import { contributionId } from "./contributions";
import styles from "./extensions.module.css";

const permissions: Record<string, string> = {
  process:
    "Can start programs on your computer when you run its commands or agents.",
  network: "Can open HTTPS links when you run its commands.",
};

function listRows(manifest: ExtensionManifest) {
  const c = manifest.contributes;
  return [
    ["Themes", c.themes],
    ["Voices", c.voices],
    ["Workflows", c.workflows],
    ["Environment templates", c.environmentTemplates],
    ["ACP agents", c.acpAgents],
  ] as const;
}

function label(value: unknown) {
  return value &&
    typeof value === "object" &&
    "name" in value &&
    typeof value.name === "string"
    ? value.name
    : (contributionId(value) ?? "Unnamed");
}

export function ExtensionSettings({
  host,
  root,
}: {
  host: HostConnection;
  root?: string;
}) {
  const [installed, setInstalled] = useState<ExtensionInstalled[]>([]);
  const [locating, setLocating] = useState(false);
  const [path, setPath] = useState("");
  const [review, setReview] = useState<{
    inspection: ExtensionInspection;
    path: string;
  }>();
  const [grants, setGrants] = useState<string[]>([]);
  const [error, setError] = useState<string>();
  const [busy, setBusy] = useState(false);
  useEffect(() => {
    let alive = true,
      sequence = 0;
    const refresh = () => {
      const request = ++sequence;
      void host
        .call("extensions.list", {})
        .then((items) => {
          if (alive && sequence === request) setInstalled(items);
        })
        .catch(showError);
    };
    const stop = host.on("extensions.changed", refresh);
    refresh();
    return () => {
      alive = false;
      stop();
    };
  }, [host]);

  async function inspect() {
    setBusy(true);
    setError(undefined);
    try {
      const value = path.trim();
      if (!value) throw new Error("Enter the folder path.");
      const absolute = /^(?:[/\\]|[A-Z]:)/i.test(value)
        ? value
        : root
          ? root + (root.startsWith("/") ? "/" : "\\") + value
          : value;
      const inspection = await host.call("extensions.inspect", {
        path: absolute,
      });
      if (inspection.manifest && inspection.errors.length === 0) {
        for (const [validate, docs] of [
          [parseTheme, inspection.manifest.contributes.themes],
          [parseVoice, inspection.manifest.contributes.voices],
        ] as const) {
          for (const doc of docs) {
            try {
              validate(doc);
            } catch (reason) {
              inspection.errors.push(HostError.from(reason).message);
            }
          }
        }
      }
      setReview({ inspection, path: absolute });
      setGrants([]);
      setLocating(false);
    } catch (reason) {
      setError(HostError.from(reason).message);
    } finally {
      setBusy(false);
    }
  }

  async function install() {
    if (!review?.inspection.manifest || review.inspection.errors.length) return;
    setBusy(true);
    setError(undefined);
    const { path, inspection } = review;
    const args = {
      path,
      grantedPermissions: grants,
      fingerprint: inspection.fingerprint ?? undefined,
    };
    try {
      try {
        await host.call("extensions.install", args);
      } catch (reason) {
        if (HostError.from(reason).code !== "already_exists") throw reason;
        if (
          (await confirm({
            title: "Replace installed extension?",
            body: "The installed version and its permissions will be replaced by the reviewed version.",
            actions: [
              { id: "replace", label: "Replace", variant: "primary" },
              { id: "cancel", label: "Cancel" },
            ],
            cancelId: "cancel",
          })) !== "replace"
        )
          return;
        await host.call("extensions.install", { ...args, replace: true });
      }
      setReview(undefined);
      showToast("Extension installed and enabled");
    } catch (reason) {
      setError(HostError.from(reason).message);
    } finally {
      setBusy(false);
    }
  }

  async function uninstall(item: ExtensionInstalled) {
    if (
      (await confirm({
        title: `Uninstall ${item.inspection.manifest?.name ?? item.id}?`,
        body: "Its installed contributions will be removed.",
        actions: [
          { id: "remove", label: "Uninstall" },
          { id: "cancel", label: "Cancel" },
        ],
        cancelId: "cancel",
      })) === "remove"
    ) {
      await host.call("extensions.uninstall", { id: item.id });
    }
  }

  return (
    <section className={styles.section} aria-label="Installed Extensions">
      <Button
        variant="primary"
        onClick={() => {
          setLocating(true);
          setPath("");
          setError(undefined);
        }}
      >
        Install from Folder…
      </Button>
      {installed.map((item) => {
        const manifest = item.inspection.manifest;
        const c = manifest?.contributes;
        return (
          <article
            className={styles.card}
            key={item.id}
            aria-label={manifest?.name ?? item.id}
          >
            <header>
              <strong>{manifest?.name ?? item.id}</strong>
              <small>
                {item.id} · {manifest?.version ?? "Version unavailable"}
              </small>
            </header>
            <div className={styles.row}>
              <Switch
                label={`Enable ${manifest?.name ?? item.id}`}
                checked={item.enabled}
                onChange={(enabled) =>
                  void host
                    .call("extensions.setEnabled", { id: item.id, enabled })
                    .catch(showError)
                }
              />
              {item.grantedPermissions.map((permission) => (
                <code key={permission}>{permission}</code>
              ))}
              <Button
                size="sm"
                onClick={() => void uninstall(item).catch(showError)}
              >
                Uninstall
              </Button>
            </div>
            {c && (
              <p>
                {c.themes.length} themes · {c.voices.length} voices ·{" "}
                {Object.keys(c.keybindings).length} shortcuts ·{" "}
                {c.workflows.length} workflows · {c.environmentTemplates.length}{" "}
                templates · {c.acpAgents.length} agents · {c.commands.length}{" "}
                commands
              </p>
            )}
            {!!item.inspection.errors.length && (
              <ul role="alert">
                {item.inspection.errors.map((message) => (
                  <li key={message}>{message}</li>
                ))}
              </ul>
            )}
          </article>
        );
      })}
      {!installed.length && <p>No extensions installed.</p>}
      {locating && (
        <ModalFrame
          label="Install Extension from Folder"
          cancel={() => {
            if (!busy) setLocating(false);
          }}
        >
          <form
            className={styles.form}
            onSubmit={(event) => {
              event.preventDefault();
              void inspect();
            }}
          >
            <h2>Install from Folder</h2>
            <p>
              Choose a folder inside a registered workspace containing
              viscosity-extension.json.
            </p>
            <TextInput
              aria-label="Extension folder path"
              value={path}
              onChange={(event) => setPath(event.target.value)}
              data-initial-focus=""
            />
            {error && <p role="alert">{error}</p>}
            <div className={styles.row}>
              <Button onClick={() => setLocating(false)}>Cancel</Button>
              <Button
                type="submit"
                variant="primary"
                disabled={busy || !path.trim()}
              >
                Inspect
              </Button>
            </div>
          </form>
        </ModalFrame>
      )}
      {review && (
        <ModalFrame
          label="Review Extension"
          cancel={() => {
            if (!busy) setReview(undefined);
          }}
        >
          <section className={styles.form}>
            <h2>{review.inspection.manifest?.name ?? "Invalid extension"}</h2>
            {!!review.inspection.errors.length && (
              <ul role="alert">
                {review.inspection.errors.map((message, index) => (
                  <li key={index}>{message}</li>
                ))}
              </ul>
            )}
            {review.inspection.manifest && (
              <Review
                manifest={review.inspection.manifest}
                grants={grants}
                setGrants={setGrants}
              />
            )}
            {error && <p role="alert">{error}</p>}
            <div className={styles.row}>
              <Button onClick={() => setReview(undefined)}>Close</Button>
              <Button
                variant="primary"
                disabled={
                  busy ||
                  !!review.inspection.errors.length ||
                  !review.inspection.manifest ||
                  grants.length !==
                    review.inspection.manifest.permissions.length
                }
                onClick={() => void install()}
              >
                Install and Enable
              </Button>
            </div>
          </section>
        </ModalFrame>
      )}
    </section>
  );
}

function Review({
  manifest,
  grants,
  setGrants,
}: {
  manifest: ExtensionManifest;
  grants: string[];
  setGrants(values: string[]): void;
}) {
  const bindings = mergeBindings(
    bindingsForLayout(getSetting("layout.mode")),
    getSetting("keybindings.overrides"),
  );
  const commands = new Map(listCommands().map((item) => [item.id, item.title]));
  return (
    <>
      <p>
        {manifest.id} · {manifest.version}
        {manifest.author ? ` · ${manifest.author}` : ""}
      </p>
      {manifest.description && <p>{manifest.description}</p>}
      <h3>Contributions</h3>
      {listRows(manifest)
        .filter(([, entries]) => entries.length > 0)
        .map(([kind, entries]) => (
          <div key={kind}>
            <h4>{kind}</h4>
            <ul>
              {entries.map((entry, index) => (
                <li key={index}>
                  {label(entry)}
                  {kind === "Workflows" &&
                    entry &&
                    typeof entry === "object" &&
                    "crew" in entry && (
                      <details>
                        <summary>Goal and workflow instructions</summary>
                        <pre>
                          {JSON.stringify(
                            {
                              goalTemplate:
                                "goalTemplate" in entry
                                  ? entry.goalTemplate
                                  : undefined,
                              crew: entry.crew,
                            },
                            null,
                            2,
                          )}
                        </pre>
                      </details>
                    )}
                  {kind === "ACP agents" &&
                    entry &&
                    typeof entry === "object" &&
                    "command" in entry && (
                      <pre>
                        {JSON.stringify([
                          entry.command,
                          ...("args" in entry && Array.isArray(entry.args)
                            ? entry.args
                            : []),
                        ])}
                      </pre>
                    )}
                </li>
              ))}
            </ul>
          </div>
        ))}
      {!!Object.keys(manifest.contributes.keybindings).length && (
        <div>
          <h4>Keybindings</h4>
          <ul>
            {Object.entries(manifest.contributes.keybindings).map(
              ([id, chord]) => {
                if (!chord) return null;
                const overlap = bindingConflicts(bindings, id, chord, isMac());
                const current = bindings.find((item) => item.id === id)?.chord;
                return (
                  <li key={id}>
                    {commands.get(id) ?? id} · <kbd>{chord}</kbd>
                    {current && current !== chord
                      ? ` · Current ${current}`
                      : ""}
                    {overlap.length
                      ? ` · Conflicts with ${overlap.map((other) => commands.get(other) ?? other).join(", ")}`
                      : ""}
                  </li>
                );
              },
            )}
          </ul>
        </div>
      )}
      {!!manifest.contributes.commands.length && (
        <div>
          <h4>Commands</h4>
          <ul>
            {manifest.contributes.commands.map(({ id, title, run }) => (
              <li key={id}>
                {title}
                <pre>
                  {run.type === "task"
                    ? JSON.stringify(run.argv)
                    : run.type === "openUrl"
                      ? run.url
                      : run.template}
                </pre>
              </li>
            ))}
          </ul>
        </div>
      )}
      <h3>Permissions</h3>
      {manifest.permissions.length ? (
        manifest.permissions.map((item) => (
          <label key={item} className={styles.permission}>
            <input
              type="checkbox"
              checked={grants.includes(item)}
              onChange={(event) =>
                setGrants(
                  event.target.checked
                    ? [...grants, item]
                    : grants.filter((permission) => permission !== item),
                )
              }
            />
            <span>
              <strong>{item}</strong> ·{" "}
              {permissions[item] ?? "Unknown permission"}
            </span>
          </label>
        ))
      ) : (
        <p>No permissions requested.</p>
      )}
    </>
  );
}
