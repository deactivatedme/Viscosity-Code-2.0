import { saveWorkflow } from "../workflows/settings";
import { useEffect, useState } from "react";
import { Button } from "../../design/primitives/controls";
import { ModalFrame } from "../../design/primitives/Dialog";
import type { HostConnection } from "../../host/connection";
import { HostError } from "../../host/connection";
import { listCommands, registerCommand } from "../../shell/commands";
import { keybindings } from "../../shell/keybindings";
import { showToast } from "../../shell/toasts";
import { getSetting, setSetting } from "../settings/settingsStore";
import { decodeShare } from "./codec";
import { saveCustom } from "./library";
import { adapterNames, bindingsReview, importCrew } from "./model";
import type { Item, SharedRole } from "./model";
import styles from "./share.module.css";

function knownCommands() {
  return new Set([
    ...keybindings.values(),
    ...listCommands()
      .filter((command) => !command.hidden)
      .map(({ id }) => id),
  ]);
}
function Role({
  label,
  role,
  available,
}: {
  label: string;
  role: SharedRole;
  available: ReadonlySet<string>;
}) {
  const name = role.adapter.id
    ? adapterNames[role.adapter.id]
    : (role.adapter.provider ?? role.adapter.kind);
  return (
    <div>
      <strong>
        {label}: {name}
      </strong>
      {(!role.adapter.id || !available.has(role.adapter.id)) && (
        <small> · needs an agent chosen</small>
      )}
      {role.model && <p>Model: {role.model}</p>}
      <p>Permission mode: {role.permissionMode}</p>
      {role.instructions && <pre>{role.instructions}</pre>}
    </div>
  );
}
function Details({
  item,
  available,
}: {
  item: Item;
  available: ReadonlySet<string>;
}) {
  switch (item.kind) {
    case "theme":
      return (
        <div className={styles.swatches}>
          {item.data.type}
          {["bg-0", "bg-2", "fg-0", "accent", "err"].map((key) => (
            <i
              key={key}
              title={key}
              style={{ background: item.data.colors[key] }}
            />
          ))}
        </div>
      );
    case "voice":
      return (
        <div>
          <p>{Object.keys(item.data.strings).length} strings</p>
          <ul>
            {Object.values(item.data.strings)
              .slice(0, 3)
              .map((line, i) => (
                <li key={i}>{line}</li>
              ))}
          </ul>
        </div>
      );
    case "workflow":
      return (
        <div>
          {item.data.description && <p>{item.data.description}</p>}
          <p>Goal template</p>
          <pre>{item.data.goalTemplate}</pre>
          {item.data.variables.length > 0 && (
            <p>
              Variables:{" "}
              {item.data.variables.map(({ label }) => label).join(", ")}
            </p>
          )}
          <Details
            item={{ kind: "crew", name: item.name, data: item.data.crew }}
            available={available}
          />
        </div>
      );
    case "crew":
      return (
        <div className={styles.roles}>
          <p className={styles.notice}>
            Instructions from a share code are sent to your agents. Read them
            before importing.
          </p>
          <Role
            label="Planner"
            role={item.data.planner}
            available={available}
          />
          {item.data.implementers.map((role, i) => (
            <Role
              key={i}
              label={`Implementer ${i + 1}`}
              role={role}
              available={available}
            />
          ))}
          {item.data.reviewer && (
            <Role
              label="Reviewer"
              role={item.data.reviewer}
              available={available}
            />
          )}
        </div>
      );
    case "keybindings": {
      const existing = {
        ...Object.fromEntries(
          [...keybindings].map(([chord, id]) => [id, chord]),
        ),
        ...getSetting("keybindings.overrides"),
      };
      const { bindings, replaced, dropped } = bindingsReview(
        item.data,
        existing,
        knownCommands(),
      );
      return (
        <div>
          <p>
            {Object.keys(bindings).length} bindings · {dropped} unknown commands
            dropped
          </p>
          {replaced.length > 0 && (
            <ul>
              {replaced.map((id) => (
                <li key={id}>
                  {id}: {existing[id] ?? "Unbound"} →{" "}
                  {bindings[id] ?? "Unbound"}
                </li>
              ))}
            </ul>
          )}
        </div>
      );
    }
  }
}

export function ShareHost({ host }: { host: HostConnection }) {
  const [open, setOpen] = useState(false);
  const [code, setCode] = useState("");
  const [items, setItems] = useState<Item[]>();
  const [selected, select] = useState<boolean[]>([]);
  const [available, setAvailable] = useState<Set<string>>(() => new Set());
  const [error, setError] = useState("");
  const [busy, setBusy] = useState(false);
  useEffect(
    () =>
      registerCommand({
        id: "share.import",
        category: "Share",
        title: "Import Share Code…",
        run: () => {
          setCode("");
          setItems(undefined);
          setError("");
          setOpen(true);
        },
      }),
    [],
  );
  if (!open) return null;

  async function review() {
    setError("");
    setBusy(true);
    try {
      const item = await decodeShare(code);
      const contents = item.kind === "pack" ? item.data.items : [item];
      if (
        contents.some(
          (item) => item.kind === "crew" || item.kind === "workflow",
        )
      ) {
        const { adapters } = await host.call("agents.adapters", {});
        setAvailable(
          new Set(
            adapters
              .filter(({ status }) => status.installed)
              .map(({ descriptor }) => descriptor.id),
          ),
        );
      }
      setItems(contents);
      select(contents.map(() => true));
    } catch (error) {
      setError(HostError.from(error).message);
    } finally {
      setBusy(false);
    }
  }

  async function apply() {
    if (!items) return;
    setError("");
    setBusy(true);
    let count = 0;
    try {
      for (const [index, item] of items.entries()) {
        if (!selected[index]) continue;
        if (item.kind === "theme" || item.kind === "voice") {
          if (await saveCustom(item.data)) count++;
        } else if (item.kind === "crew") {
          const { crews } = await host.call("crews.list", {});
          const names = new Set(crews.map(({ name }) => name));
          let name = item.name,
            attempt = 2;
          if (names.has(name)) name = item.name + " (imported)";
          while (names.has(name)) name = `${item.name} (imported ${attempt++})`;
          await host.call("crews.save", {
            name,
            crew: importCrew(item.data, available),
          });
          count++;
        } else if (item.kind === "workflow") {
          await saveWorkflow({
            ...item.data,
            id: crypto.randomUUID(),
            name: item.name,
            crew: importCrew(item.data.crew, available),
          });
          count++;
        } else {
          const old = getSetting("keybindings.overrides");
          const { bindings } = bindingsReview(item.data, old, knownCommands());
          await setSetting("keybindings.overrides", { ...old, ...bindings });
          count++;
        }
      }
      showToast(`${count} share items imported`);
      setOpen(false);
    } catch (error) {
      setError(HostError.from(error).message);
    } finally {
      setBusy(false);
    }
  }
  return (
    <ModalFrame
      label={items ? "Review Share Code" : "Import Share Code"}
      cancel={() => {
        if (!busy) setOpen(false);
      }}
    >
      <form
        className={styles.form}
        onSubmit={(event) => {
          event.preventDefault();
          if (!busy) void (items ? apply() : review());
        }}
      >
        <h2>{items ? "Review Share Code" : "Import Share Code"}</h2>
        {items ? (
          <div className={styles.review}>
            {items.map((item, index) => (
              <section key={index}>
                <label>
                  <input
                    type="checkbox"
                    checked={selected[index]}
                    onChange={(event) =>
                      select((old) =>
                        old.map((value, i) =>
                          i === index ? event.target.checked : value,
                        ),
                      )
                    }
                  />
                  <strong>{item.name}</strong> · {item.kind}
                </label>
                <Details item={item} available={available} />
              </section>
            ))}
          </div>
        ) : (
          <textarea
            rows={7}
            aria-label="Share code"
            data-initial-focus=""
            value={code}
            onChange={(event) => setCode(event.target.value)}
          />
        )}
        {error && (
          <p role="alert" className={styles.error}>
            {error}
          </p>
        )}
        <div className={styles.actions}>
          <Button disabled={busy} onClick={() => setOpen(false)}>
            Cancel
          </Button>
          {items && (
            <Button disabled={busy} onClick={() => setItems(undefined)}>
              Back
            </Button>
          )}
          <Button
            type="submit"
            variant="primary"
            disabled={busy || (items ? !selected.some(Boolean) : !code.trim())}
          >
            {items ? "Import" : "Review"}
          </Button>
        </div>
      </form>
    </ModalFrame>
  );
}
