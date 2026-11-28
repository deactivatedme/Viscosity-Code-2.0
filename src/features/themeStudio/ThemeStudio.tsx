import { serifStack } from "../../design/theme";
import { useAction } from "../../shell/useAction";
import { useEffect, useRef, useState } from "react";
import type { CSSProperties } from "react";
import { FileCode, Folder } from "lucide-react";
import { Button, TextInput } from "../../design/primitives/controls";
import { Select, Switch } from "../../design/primitives/settingsControls";
import type { Theme } from "../../design/theme";
import { parseTheme } from "../../design/theme";
import { themeLibrary } from "../settings/themeLibrary";
import { getSetting, setSetting, useSetting } from "../settings/settingsStore";
import { ShareButton } from "../share/ShareButton";
import { saveCustom } from "../share/library";
import { showError, showToast } from "../../shell/toasts";
import { components, contrast, hex } from "./colors";
import styles from "./studio.module.css";

const groups: Record<string, string[]> = {
  Surfaces: ["bg-0", "bg-1", "bg-2", "bg-3", "bg-4"],
  Lines: ["line-1", "line-2"],
  Text: ["fg-0", "fg-1", "fg-2", "fg-3"],
  Accent: ["accent", "accent-fg", "focus"],
  Status: ["ok", "warn", "err", "info"],
  Effects: ["selection", "overlay", "shadow"],
};

function studioState() {
  const themes = themeLibrary(getSetting("appearance.customThemes"));
  const active =
    themes.find(({ id }) => id === getSetting("appearance.theme")) ?? themes[0];
  const [stored, source] = getSetting("themeStudio.draft");
  // The draft includes unfinished field text. Its structure comes from the validated source.
  if (
    stored &&
    typeof stored === "object" &&
    !Array.isArray(stored) &&
    source &&
    typeof source === "string"
  ) {
    const draft = stored as unknown as Theme;
    if (
      draft.schema === "viscosity-theme/1" &&
      typeof draft.id === "string" &&
      typeof draft.name === "string" &&
      draft.colors &&
      draft.syntax &&
      draft.terminal
    ) {
      return {
        draft: {
          ...active,
          ...draft,
          colors: { ...active.colors, ...draft.colors },
          syntax: { ...active.syntax, ...draft.syntax },
          terminal: { ...active.terminal, ...draft.terminal },
        },
        source,
      };
    }
  }
  return {
    draft: {
      ...active,
      id: active.id + "-draft",
      name: active.name + " Draft",
    },
    source: active.id,
  };
}

function ColorRow({
  name,
  value,
  change,
}: {
  name: string;
  value: string;
  change(value: string): void;
}) {
  const input = useRef<HTMLInputElement>(null);
  const color = hex(value, false);
  return (
    <div className={styles.colorRow}>
      <span>{name}</span>
      <Button
        aria-label={`Pick ${name} color`}
        size="sm"
        className={styles.swatch}
        style={{ background: color ? value : undefined }}
        onClick={() => input.current?.click()}
      />
      <input
        ref={input}
        type="color"
        aria-label={`${name} color picker`}
        className={styles.nativeColor}
        tabIndex={-1}
        value={color ?? "#000000"}
        onChange={(event) => change(event.target.value)}
      />
      <TextInput
        aria-label={name}
        aria-invalid={!color}
        value={value}
        onChange={(event) => change(event.target.value)}
      />
    </div>
  );
}
function MonacoPreview({ theme }: { theme: Theme }) {
  const frame = useRef<HTMLIFrameElement>(null);
  const [ready, setReady] = useState(false);
  useEffect(() => {
    const listener = (event: MessageEvent) => {
      if (
        event.source === frame.current?.contentWindow &&
        event.origin === location.origin &&
        event.data === "viscosity-theme-preview-ready"
      )
        setReady(true);
    };
    window.addEventListener("message", listener);
    return () => window.removeEventListener("message", listener);
  }, []);
  useEffect(() => {
    if (ready)
      frame.current?.contentWindow?.postMessage(
        { kind: "viscosity-theme-draft", theme },
        location.origin === "null" ? "*" : location.origin,
      );
  }, [ready, theme]);
  return (
    <iframe
      ref={frame}
      onLoad={() => setReady(true)}
      title="Theme Studio TypeScript"
      className={styles.editor}
      src={new URL("theme-preview.html", document.baseURI).href}
    />
  );
}
function Preview({ theme }: { theme: Theme }) {
  const vars: Record<string, string> = {};
  for (const [prefix, colors] of [
    ["", theme.colors],
    ["syntax-", theme.syntax],
    ["term-", theme.terminal],
  ] as const) {
    for (const [key, color] of Object.entries(colors))
      vars[`--vc-${prefix}${key}`] = color;
  }
  for (const key of ["radius-1", "radius-2"] as const)
    vars[`--vc-${key}`] =
      theme.shape?.[key] ?? (key === "radius-1" ? "2px" : "4px");
  for (const key of ["bg-0", "bg-1", "bg-2"])
    vars[`--vc-${key}-solid`] = theme.colors[key];

  for (const key of ["display", "prose"] as const)
    vars[`--vc-font-${key}`] =
      theme.typography?.[key] === "serif" ? serifStack : "var(--vc-font-ui)";
  const [notice, setNotice] = useState("Preview notification");
  const [toggle, setToggle] = useState(true);
  return (
    <section
      aria-label="Theme draft preview"
      className={styles.preview}
      style={vars as CSSProperties}
    >
      <div className={styles.previewShell}>
        <aside>
          <strong>Explorer</strong>
          <span>
            <Folder size={14} /> src
          </span>
          <span>
            <FileCode size={14} /> project.ts
          </span>
        </aside>
        <div>
          <div className={styles.tab} role="tab" aria-selected="true">
            project.ts
          </div>
          <MonacoPreview theme={theme} />
        </div>
      </div>
      <section className={styles.terminal} aria-label="Terminal color sample">
        <strong>Terminal</strong>
        <div>$ printf "ANSI palette"</div>
        <div className={styles.ansi}>
          {Object.keys(theme.terminal)
            .filter(
              (key) =>
                !["background", "foreground", "cursor", "selection"].includes(
                  key,
                ),
            )
            .map((name) => (
              <span key={name} style={{ color: theme.terminal[name] }}>
                {name.replace(/^bright/, "bright ")}
              </span>
            ))}
        </div>
      </section>
      <div className={styles.samples}>
        <Button
          variant="primary"
          onClick={() => setNotice("Primary action preview")}
        >
          Primary
        </Button>
        <Button onClick={() => setNotice("Secondary action preview")}>
          Secondary
        </Button>
        <TextInput aria-label="Sample input" placeholder="Search files" />
        <Switch label="Preview switch" checked={toggle} onChange={setToggle} />
      </div>
      <div role="status" className={styles.toast}>
        {notice}
      </div>
      <section className={styles.dialogSample} aria-label="Dialog sample">
        <strong>Open folder</strong>
        <p>Select a workspace to browse its files.</p>
        <Button
          variant="primary"
          onClick={() => setNotice("Dialog action preview")}
        >
          Open
        </Button>
      </section>
    </section>
  );
}
const contrastPairs = [
  ["fg-0", "bg-0", 4.5],
  ["fg-1", "bg-0", 4.5],
  ["fg-2", "bg-1", 3],
  ["accent-fg", "accent", 4.5],
  ["err", "bg-0", 4.5],
] as const;

export function ThemeStudio() {
  const [initial] = useState(studioState);
  const [draft, setDraft] = useState(initial.draft);
  const [source, setSource] = useState(initial.source);
  const [busy, setBusy] = useState(false);
  const all = themeLibrary(useSetting("appearance.customThemes"));
  const original = all.find(({ id }) => id === source) ?? all[0];
  const [lastValid, setLastValid] = useState(original);
  let valid: Theme | undefined;
  try {
    const theme = parseTheme(draft);
    if (
      [theme.colors, theme.syntax, theme.terminal].every((values) =>
        Object.values(values).every((color) => components(color) !== undefined),
      )
    )
      valid = theme;
  } catch {
    /* Unfinished field text stays in the draft until corrected. */
  }
  const preview = valid ?? lastValid;

  useEffect(() => {
    try {
      const current = parseTheme(draft);
      if (
        [current.colors, current.syntax, current.terminal].every((values) =>
          Object.values(values).every(
            (color) => components(color) !== undefined,
          ),
        )
      )
        setLastValid(current);
    } catch {
      /* Leave the last valid preview active. */
    }
  }, [draft]);

  const pending = useRef<{ draft: Theme; source: string } | undefined>(
    undefined,
  );
  useEffect(() => {
    pending.current = { draft, source };
    const timer = window.setTimeout(() => {
      pending.current = undefined;
      void setSetting("themeStudio.draft", [{ ...draft }, source]).catch(
        showError,
      );
    }, 220);
    return () => window.clearTimeout(timer);
  }, [draft, source]);
  useEffect(
    () => () => {
      if (pending.current) {
        const next = pending.current;
        void setSetting("themeStudio.draft", [
          { ...next.draft },
          next.source,
        ]).catch(showError);
      }
    },
    [],
  );

  function start(id: string) {
    const next = all.find((theme) => theme.id === id) ?? original;
    setSource(next.id);
    setDraft({ ...next, id: next.id + "-draft", name: next.name + " Draft" });
  }
  async function save(apply: boolean) {
    if (!valid || busy) return;
    setBusy(true);
    try {
      const stored = await saveCustom(valid, "replace");
      if (!stored) return;
      setDraft(stored as Theme);
      if (apply) await setSetting("appearance.theme", stored.id);
      showToast(apply ? `${stored.name} applied` : `${stored.name} saved`);
    } catch (error) {
      showError(error);
    } finally {
      setBusy(false);
    }
  }
  const saveDraft = useAction(
    "themes.studio.save",
    "Save as Custom Theme",
    "Themes",
    () => save(false),
    !valid || busy,
  );
  const applyDraft = useAction(
    "themes.studio.apply",
    "Apply",
    "Themes",
    () => save(true),
    !valid || busy,
  );
  const resetDraft = useAction(
    "themes.studio.reset",
    "Reset to source",
    "Themes",
    () => start(source),
  );
  const rows = (keys: string[], section: "colors" | "syntax" | "terminal") =>
    keys.map((key) => (
      <ColorRow
        key={key}
        name={section === "colors" ? key : `${section} ${key}`}
        value={draft[section][key]}
        change={(value) =>
          setDraft((old) => ({
            ...old,
            [section]: { ...old[section], [key]: value },
          }))
        }
      />
    ));
  return (
    <section aria-label="Theme Studio" className={styles.studio}>
      <header>
        <h1>Theme Studio</h1>
        <div className={styles.actions}>
          <Button disabled={!valid || busy} onClick={saveDraft}>
            Save as Custom Theme
          </Button>
          <Button
            disabled={!valid || busy}
            variant="primary"
            onClick={applyDraft}
          >
            Apply
          </Button>
          <ShareButton
            disabled={!valid}
            item={() => ({ kind: "theme", name: preview.name, data: preview })}
          />
          <Button onClick={resetDraft}>Reset to source</Button>
        </div>
      </header>
      <div className={styles.columns}>
        <div className={styles.controls}>
          <fieldset>
            <legend>Base</legend>
            <Select
              label="Start from"
              value={source}
              options={all.map(({ id }) => id)}
              format={(id) => all.find((theme) => theme.id === id)?.name ?? id}
              onChange={start}
            />
            <TextInput
              aria-label="Theme name"
              value={draft.name}
              onChange={(event) =>
                setDraft({ ...draft, name: event.target.value })
              }
            />
            <TextInput
              aria-label="Theme ID"
              value={draft.id}
              onChange={(event) =>
                setDraft({ ...draft, id: event.target.value })
              }
            />
            <Select
              label="Theme type"
              value={draft.type}
              options={["dark", "light"]}
              onChange={(type) =>
                setDraft({
                  ...draft,
                  type: type === "light" ? "light" : "dark",
                })
              }
            />
          </fieldset>
          {Object.entries(groups).map(([name, keys]) => (
            <fieldset key={name}>
              <legend>{name}</legend>
              {rows(keys, "colors")}
            </fieldset>
          ))}
          <fieldset>
            <legend>Typography</legend>
            {(["display", "prose"] as const).map((key) => (
              <Select
                key={key}
                label={key === "display" ? "Display font" : "Prose font"}
                value={draft.typography?.[key] ?? "sans"}
                options={["sans", "serif"]}
                onChange={(font) =>
                  setDraft({
                    ...draft,
                    typography: {
                      ...draft.typography,
                      [key]: font === "serif" ? "serif" : "sans",
                    },
                  })
                }
              />
            ))}
          </fieldset>
          <fieldset>
            <legend>Shape</legend>
            {(["radius-1", "radius-2"] as const).map((key) => (
              <label className={styles.slider} key={key}>
                {key}
                <input
                  aria-label={key}
                  type="range"
                  min={0}
                  max={16}
                  value={parseFloat(
                    draft.shape?.[key] ?? (key === "radius-1" ? "2" : "4"),
                  )}
                  onChange={(event) =>
                    setDraft({
                      ...draft,
                      shape: {
                        ...draft.shape,
                        [key]: event.target.value + "px",
                      },
                    })
                  }
                />
                <output>
                  {draft.shape?.[key] ?? (key === "radius-1" ? "2px" : "4px")}
                </output>
              </label>
            ))}
          </fieldset>
          <fieldset>
            <legend>Syntax</legend>
            {rows(Object.keys(draft.syntax), "syntax")}
          </fieldset>
          <fieldset>
            <legend>Terminal</legend>
            {rows(Object.keys(draft.terminal), "terminal")}
          </fieldset>
        </div>
        <div className={styles.right}>
          <Preview theme={preview} />
          <section aria-label="Contrast" className={styles.contrast}>
            <h2>Contrast</h2>
            {contrastPairs.map(([fg, bg, min]) => {
              const ratio = contrast(
                preview.colors[fg],
                preview.colors[bg],
                preview.type === "dark" ? "#000000" : "#ffffff",
              );
              return (
                <div key={fg}>
                  {fg} / {bg}:{" "}
                  {ratio === undefined
                    ? "Unavailable"
                    : ratio.toFixed(2) + ":1"}
                  {ratio !== undefined && ratio < min && (
                    <strong aria-label={`Low contrast ${fg} / ${bg}`}>
                      {" "}
                      ⚠
                    </strong>
                  )}
                </div>
              );
            })}
          </section>
        </div>
      </div>
    </section>
  );
}
