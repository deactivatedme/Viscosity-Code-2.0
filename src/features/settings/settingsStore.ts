import type { JsonValue } from "../../protocol/generated/serde_json/JsonValue";
import { create } from "zustand";
import { SingleFlight } from "../../host/singleFlight";
import type { HostConnection } from "../../host/connection";
import { showError } from "../../shell/toasts";
import { isSettingKey, registry, validSetting } from "./registry";
import type { SettingKey, SettingValue } from "./registry";

type Values = Partial<{ [K in SettingKey]: SettingValue<K> }>;
export type Scope = "user" | `workspace:${string}`;
interface SettingsState {
  user: Values;
  workspace: Values;
  workspaceScope: Scope | null;
}
export const settingsStore = create<SettingsState>(() => ({
  user: {},
  workspace: {},
  workspaceScope: null,
}));
let connection: HostConnection | undefined;
let unsubscribe: (() => void) | undefined;
let loads = new Map<Scope, Map<SettingKey, unknown>>();

function storedValue(key: SettingKey, value: unknown) {
  if (validSetting(key, value)) return value;
  console.warn(`Invalid value for ${key}; using the default`);
  return registry[key].default as SettingValue<SettingKey>;
}

export function userOnlySetting(key: SettingKey) {
  return (
    key.startsWith("background.") ||
    key.startsWith("share.") ||
    key.startsWith("lsp.") ||
    key === "workflows.items" ||
    key.startsWith("notifications.") ||
    key === "appearance.customVoices" ||
    key === "themeStudio.draft" ||
    key === "privacy.usageRetentionDays" ||
    key === "agents.acp.custom" ||
    key === "agents.claude.executable" ||
    key === "agents.codex.executable" ||
    key === "github.executable" ||
    key === "appearance.femboyMode" ||
    key === "appearance.femboyVariant" ||
    key === "appearance.femboyMode.previous"
  );
}

export function effectiveSetting<K extends SettingKey>(
  state: SettingsState,
  key: K,
): SettingValue<K> {
  const workspace = userOnlySetting(key) ? undefined : state.workspace[key];
  return (workspace ??
    state.user[key] ??
    registry[key].default) as SettingValue<K>;
}

export function getSetting<K extends SettingKey>(key: K) {
  return effectiveSetting(settingsStore.getState(), key);
}

export function useSetting<K extends SettingKey>(key: K) {
  return settingsStore((state) => effectiveSetting(state, key));
}

async function load(scope: Scope) {
  const host = connection;
  if (!host) return;
  const updates = new Map<SettingKey, unknown>();
  loads.set(scope, updates);
  try {
    const { values } = await host.call("settings.getAll", { scope });
    const state = settingsStore.getState();
    if (
      host !== connection ||
      loads.get(scope) !== updates ||
      (scope !== "user" && scope !== state.workspaceScope)
    )
      return;
    const parsed: Record<string, SettingValue<SettingKey> | undefined> =
      Object.fromEntries(
        Object.entries(values).flatMap(([key, value]) =>
          isSettingKey(key) ? [[key, storedValue(key, value)]] : [],
        ),
      );
    for (const [key, value] of updates)
      parsed[key] = value === null ? undefined : storedValue(key, value);
    settingsStore.setState(
      scope === "user" ? { user: parsed } : { workspace: parsed },
    );
    return values;
  } catch (error) {
    showError(error);
  } finally {
    if (loads.get(scope) === updates) loads.delete(scope);
  }
}

export function connectSettings(host: HostConnection) {
  unsubscribe?.();
  connection = host;
  loads = new Map();
  settingsStore.setState({ user: {}, workspace: {}, workspaceScope: null });
  const stopChanges = host.on("settings.changed", ({ scope, key, value }) => {
    const state = settingsStore.getState();
    if (
      !isSettingKey(key) ||
      (scope !== "user" && scope !== state.workspaceScope)
    )
      return;
    loads.get(scope)?.set(key, value);
    const parsed = value === null ? undefined : storedValue(key, value);
    if (scope === "user")
      settingsStore.setState({ user: { ...state.user, [key]: parsed } });
    else
      settingsStore.setState({
        workspace: { ...state.workspace, [key]: parsed },
      });
  });
  // Change events were dropped: read both scopes again.
  const stopLost = host.on("host.eventsLost", () => {
    const { workspaceScope } = settingsStore.getState();
    void load("user");
    if (workspaceScope) void load(workspaceScope);
  });
  unsubscribe = () => {
    stopChanges();
    stopLost();
  };
  return load("user");
}

export async function loadWorkspaceSettings(id: string | null) {
  const scope = id ? (`workspace:${id}` as const) : null;
  if (scope === settingsStore.getState().workspaceScope) return;
  settingsStore.setState({ workspaceScope: scope, workspace: {} });
  if (scope) await load(scope);
}

type Mutation = { value: JsonValue } | { remove: true };
const mutations = new WeakMap<
  HostConnection,
  Map<string, SingleFlight<Mutation>>
>();

function writeSetting(
  host: HostConnection,
  scope: Scope,
  key: SettingKey,
  mutation: Mutation,
) {
  let queues = mutations.get(host);
  if (!queues) {
    queues = new Map();
    mutations.set(host, queues);
  }
  const id = JSON.stringify([scope, key]);
  let queue = queues.get(id);
  if (!queue) {
    queue = new SingleFlight<Mutation>(
      (change) =>
        "remove" in change
          ? host.call("settings.remove", { scope, key })
          : host.call("settings.set", { scope, key, value: change.value }),
      (previous, next) =>
        "value" in previous && "value" in next ? next : undefined,
    );
    queues.set(id, queue);
  }
  const current = queue;
  const cleanup = () => {
    if (current.idle && queues.get(id) === current) queues.delete(id);
  };
  const done = current.push(mutation);
  void done.then(cleanup, cleanup);
  return done;
}

export async function setSetting<K extends SettingKey>(
  key: K,
  value: SettingValue<K>,
  scope: Scope = "user",
) {
  if (!validSetting(key, value)) throw new Error(`Invalid value for ${key}`);
  if (!connection) throw new Error("Settings host is unavailable");
  await writeSetting(connection, scope, key, { value });
}

export async function removeSetting(key: SettingKey, scope: Scope) {
  if (!connection) throw new Error("Settings host is unavailable");
  await writeSetting(connection, scope, key, { remove: true });
}

export async function readStoredSettings(scope: Scope) {
  if (!connection) throw new Error("Settings host is unavailable");
  return (await connection.call("settings.getAll", { scope })).values;
}

export async function restoreStoredSetting(
  key: SettingKey,
  value: JsonValue,
  scope: Scope,
) {
  if (!connection) throw new Error("Settings host is unavailable");
  await writeSetting(connection, scope, key, { value });
}
