import { ExtensionSettings } from "../extensions/ExtensionSettings";
import { contributed, extensions } from "../extensions/contributions";
import { LanguageSettings } from "../lsp/LanguageSettings";
import { Button } from "../../design/primitives/controls";
import { runCommand } from "../../shell/commands";
import { settingsNavigation } from "./navigation";
import { EnvironmentSettings } from "../environments/EnvironmentSettings";
import { PrivacySettings } from "./PrivacySettings";
import { permission as notificationPermission } from "../notifications/platform";
import { ShareSettings } from "../share/ShareSettings";
import { VoiceSettings } from "../share/VoiceSettings";
import { builtinPersonas } from "../personas/personas";
import { Plus, RotateCcw, X } from "lucide-react";
import { useEffect, useState } from "react";
import { IconButton, TextInput } from "../../design/primitives/controls";
import {
  NumberInput,
  SegmentedControl,
  Select,
  sentenceCase,
  Switch,
} from "../../design/primitives/settingsControls";
import { HostError } from "../../host/connection";
import type { HostConnection } from "../../host/connection";
import { AcpSettings } from "./AcpSettingsView";
import { BackgroundSettings } from "../background/BackgroundSettings";
import { useText, voiceLibrary } from "../voice/strings";
import { changeFemboyVariant, toggleFemboyMode } from "./femboyMode";
import { KeyboardSettings } from "./KeyboardSettings";
import { registry, validSetting } from "./registry";
import type { SettingKey, SettingValue } from "./registry";
import {
  removeSetting,
  setSetting,
  useSetting,
  settingsStore,
  userOnlySetting,
} from "./settingsStore";
import type { Scope } from "./settingsStore";
import { ThemeSettings } from "./ThemeSettings";
import { CodeshareDefaults } from "../codeshare/CodeshareSettings";
import styles from "./settings.module.css";

const categories = [
  "Appearance",
  "Privacy",
  "Notifications",
  "Checkpoints",
  "Share",
  "Codeshare",
  "Themes",
  "Background",
  "Editor",
  "Files",
  "Terminal",
  "Environments",
  "Project Intelligence",
  "Workflows",
  "Extensions",
  "Search",
  "Keyboard Shortcuts",
  "Agents",
] as const;
type Category = (typeof categories)[number];
const keys = Object.keys(registry) as SettingKey[];

function StringList({
  title,
  values,
  change,
}: {
  title: string;
  values: string[];
  change(values: string[]): void;
}) {
  const [newValue, setNewValue] = useState("");
  function add() {
    if (!newValue.trim()) return;
    change([...values, newValue.trim()]);
    setNewValue("");
  }
  return (
    <div className={styles.list}>
      {values.map((item, index) => (
        <div key={index}>
          <code>{item}</code>
          <IconButton
            size="sm"
            label={`Remove ${item}`}
            onClick={() => change(values.filter((_, at) => at !== index))}
          >
            <X size={12} />
          </IconButton>
        </div>
      ))}
      <form
        onSubmit={(event) => {
          event.preventDefault();
          add();
        }}
      >
        <TextInput
          aria-label={`Add to ${title}`}
          value={newValue}
          onChange={(event) => setNewValue(event.target.value)}
        />
        <IconButton size="sm" type="submit" label={`Add ${title} entry`}>
          <Plus size={14} />
        </IconButton>
      </form>
    </div>
  );
}

function SettingRow({
  host,
  settingKey,
  scope,
}: {
  host: HostConnection;
  settingKey: SettingKey;
  scope: Scope;
}) {
  const selected = settingsStore((state) =>
    scope === "user" ? state.user[settingKey] : state.workspace[settingKey],
  );
  const user = settingsStore((state) => state.user[settingKey]);
  const entry = registry[settingKey];
  const availableExtensions = extensions((state) => state.manifests);
  const voices = voiceLibrary([
    ...useSetting("appearance.customVoices"),
    ...contributed(availableExtensions, "voices").map(({ item }) => item),
  ]);
  const value =
    selected ?? (scope === "user" ? undefined : user) ?? entry.default;
  const inherited = scope !== "user" && selected === undefined;
  const changed =
    selected !== undefined &&
    JSON.stringify(selected) !== JSON.stringify(entry.default);
  const [error, setError] = useState<string>();
  const set = async (next: unknown) => {
    if (Object.is(next, value)) {
      setError(undefined);
      return;
    }
    if (!validSetting(settingKey, next)) {
      setError(
        settingKey === "appearance.accent"
          ? "Enter #rgb or #rrggbb, or leave it empty."
          : "Enter a valid value.",
      );
      return;
    }
    try {
      if (
        settingKey === "notifications.enabled" &&
        next === true &&
        !(await notificationPermission(host.kind, true))
      ) {
        await setSetting("notifications.enabled", false);
        setError(
          "Notifications require permission from your system or browser.",
        );
        return;
      }
      if (settingKey === "appearance.femboyMode")
        await toggleFemboyMode(Boolean(next));
      else if (
        settingKey === "appearance.femboyVariant" &&
        (next === "light" || next === "night")
      )
        await changeFemboyVariant(next);
      else
        await setSetting(settingKey, next as SettingValue<SettingKey>, scope);
      setError(undefined);
    } catch (error) {
      setError(HostError.from(error).message);
    }
  };
  const reset = async () => {
    try {
      if (settingKey === "appearance.femboyMode") await toggleFemboyMode(false);
      if (settingKey === "appearance.femboyVariant")
        await changeFemboyVariant("light");
      await removeSetting(settingKey, scope);
      setError(undefined);
    } catch (error) {
      setError(HostError.from(error).message);
    }
  };
  if (
    entry.type === "json-array" ||
    entry.type === "json-object" ||
    entry.type === "json-map"
  )
    return null;
  return (
    <div className={styles.row} data-modified={changed}>
      <div className={styles.description}>
        <p>{entry.title}</p>
        <div>{entry.description}</div>
        <code>{settingKey}</code>
        {inherited && <small>inherited from User</small>}
        {error && (
          <small role="alert" className={styles.error}>
            {error}
          </small>
        )}
      </div>
      <div className={styles.control}>
        {settingKey === "agents.defaultPersona" ? (
          <Select
            label={entry.title}
            options={["None", ...builtinPersonas.map(({ name }) => name)]}
            value={
              builtinPersonas.find(({ id }) => id === value)?.name ?? "None"
            }
            onChange={(name) =>
              void set(
                builtinPersonas.find((item) => item.name === name)?.id ?? "",
              )
            }
          />
        ) : settingKey === "appearance.voice" ? (
          <Select
            label={entry.title}
            value={String(value)}
            options={voices.map(({ id }) => id)}
            format={(id) =>
              voices.find((voice) => voice.id === id)?.name ?? "Default"
            }
            onChange={(id) => void set(id)}
          />
        ) : entry.type === "boolean" ? (
          <Switch
            label={entry.title}
            checked={Boolean(value)}
            onChange={(next) => void set(next)}
          />
        ) : entry.type === "number" ? (
          <NumberInput
            label={entry.title}
            value={Number(value)}
            min={entry.min}
            max={entry.max}
            integer={"integer" in entry ? entry.integer : true}
            onChange={(next) => void set(next)}
            onError={setError}
          />
        ) : entry.type === "enum" ? (
          <Select
            label={entry.title}
            value={String(value)}
            options={entry.enumValues}
            format={sentenceCase}
            onChange={(next) => void set(next)}
          />
        ) : entry.type === "string[]" ? (
          <StringList
            title={entry.title}
            values={value as string[]}
            change={(next) => void set(next)}
          />
        ) : (
          <TextInput
            key={String(value)}
            aria-label={entry.title}
            defaultValue={String(value)}
            aria-invalid={!!error}
            onBlur={(event) => void set(event.currentTarget.value)}
            onKeyDown={(event) => {
              if (event.key === "Enter") {
                event.preventDefault();
                void set(event.currentTarget.value);
              }
              if (event.key === "Escape") {
                event.currentTarget.value = String(value);
                setError(undefined);
              }
            }}
          />
        )}
        {selected !== undefined && (
          <IconButton
            size="sm"
            label={`Reset ${entry.title}`}
            onClick={() => void reset()}
          >
            <RotateCcw size={13} />
          </IconButton>
        )}
      </div>
    </div>
  );
}

export function SettingsView({
  host,
  root,
  open,
}: {
  host: HostConnection;
  root?: string;
  open(path: string): void;
}) {
  const title = useText("settings.title");
  const [category, setCategory] = useState<Category>(() =>
    settingsNavigation.getState().open ? "Environments" : "Appearance",
  );
  const openEnvironment = settingsNavigation((state) => state.open);
  useEffect(() => {
    if (!openEnvironment) return;
    setCategory("Environments");
    settingsNavigation.setState({ open: 0 });
  }, [openEnvironment]);
  const [query, setQuery] = useState("");
  const [target, setTarget] = useState<"user" | "workspace">("user");
  const workspace = settingsStore((state) => state.workspaceScope);
  const scope =
    target === "workspace" && workspace && category !== "Background"
      ? workspace
      : "user";
  const text = query.trim().toLowerCase();
  const visible = keys.filter((key) => {
    const entry = registry[key];
    if (
      ("hidden" in entry && entry.hidden) ||
      key === "appearance.theme" ||
      entry.type === "json-array" ||
      entry.type === "json-object"
    )
      return false;
    if (text)
      return `${entry.title} ${entry.description} ${key}`
        .toLowerCase()
        .includes(text);
    return (
      (entry.category === "Layout" ? "Appearance" : entry.category) === category
    );
  });

  const custom = registry["agents.acp.custom"];
  const showAcp = text
    ? `${custom.title} ${custom.description} ${custom.key}`
        .toLowerCase()
        .includes(text)
    : category === "Agents";

  return (
    <div className={styles.settings} aria-label={title}>
      <nav className={styles.nav} aria-label="Settings categories">
        {categories.map((name) => (
          <button
            type="button"
            key={name}
            aria-current={category === name && !text ? "page" : undefined}
            onClick={() => {
              setCategory(name);
              setQuery("");
            }}
          >
            {name}
          </button>
        ))}
      </nav>
      <div className={styles.area}>
        <div className={styles.content}>
          <div className={styles.top}>
            <TextInput
              aria-label="Search settings"
              placeholder="Search settings"
              value={query}
              onChange={(event) => setQuery(event.target.value)}
            />
            <SegmentedControl<"user" | "workspace">
              label="Settings scope"
              value={scope === "user" ? "user" : "workspace"}
              onChange={setTarget}
              choices={[
                { value: "user", label: "User" },
                {
                  value: "workspace",
                  label: "Workspace",
                  disabled: !workspace || category === "Background",
                  title: !workspace
                    ? "Open a workspace to change its settings"
                    : undefined,
                },
              ]}
            />
          </div>
          <h1>{text ? "Search results" : category}</h1>
          {!text && category === "Themes" ? (
            <ThemeSettings host={host} root={root} open={open} scope={scope} />
          ) : !text && category === "Share" ? (
            <ShareSettings host={host} />
          ) : !text && category === "Background" ? (
            <BackgroundSettings host={host} />
          ) : !text && category === "Keyboard Shortcuts" ? (
            <KeyboardSettings />
          ) : !text && category === "Extensions" ? (
            <ExtensionSettings host={host} root={root} />
          ) : !text && category === "Workflows" ? (
            <Button onClick={() => void runCommand("workflows.open")}>
              Open Workflows
            </Button>
          ) : !text && category === "Environments" ? (
            <>
              <EnvironmentSettings host={host} scope={scope} />
              {visible.map((key) => (
                <SettingRow
                  key={scope + key}
                  host={host}
                  settingKey={key}
                  scope={scope}
                />
              ))}
            </>
          ) : visible.length || showAcp ? (
            visible.map((key) => (
              <SettingRow
                key={scope + key}
                host={host}
                settingKey={key}
                scope={userOnlySetting(key) ? "user" : scope}
              />
            ))
          ) : (
            <p className={styles.empty}>No matching settings</p>
          )}
          {showAcp && <AcpSettings />}
          {!text && category === "Editor" && <LanguageSettings />}
          {!text && category === "Codeshare" && <CodeshareDefaults />}
          {!text && category === "Privacy" && <PrivacySettings host={host} />}
          {!text && category === "Appearance" && (
            <VoiceSettings scope={scope} />
          )}
        </div>
      </div>
    </div>
  );
}
