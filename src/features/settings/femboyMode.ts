import { builtinWallpaperKeys } from "../background/wallpapers";
import { femboyPreset, restorePlan, snapshotPreset } from "./femboyPreset";
import type { FemboyVariant, SavedSetting } from "./femboyPreset";
import {
  getSetting,
  readStoredSettings,
  removeSetting,
  restoreStoredSetting,
  setSetting,
  settingsStore,
} from "./settingsStore";

let pending = Promise.resolve();

function serialized(action: () => Promise<void>) {
  const operation = pending.then(action);
  pending = operation.catch(() => {});
  return operation;
}

async function restore(actions: SavedSetting[]) {
  for (const action of actions) {
    if ("unset" in action) await removeSetting(action.key, action.scope);
    else await restoreStoredSetting(action.key, action.value, action.scope);
  }
}

export function toggleFemboyMode(next?: boolean) {
  return serialized(async () => {
    const enabled = getSetting("appearance.femboyMode");
    if ((next ?? !enabled) === enabled) return;
    if (enabled) {
      await restore(restorePlan(getSetting("appearance.femboyMode.previous")));
      await setSetting("appearance.femboyMode", false);
      await removeSetting("appearance.femboyMode.previous", "user");
      return;
    }
    const { workspaceScope } = settingsStore.getState();
    const [user, workspace] = await Promise.all([
      readStoredSettings("user"),
      workspaceScope
        ? readStoredSettings(workspaceScope)
        : Promise.resolve(undefined),
    ]);
    const preset = femboyPreset(
      getSetting("appearance.femboyVariant"),
      builtinWallpaperKeys,
    );
    const previous = snapshotPreset(
      preset,
      user,
      workspaceScope && workspace
        ? { scope: workspaceScope, values: workspace }
        : undefined,
    );
    await setSetting("appearance.femboyMode.previous", previous);
    try {
      for (const { key, scope } of previous) {
        const value = preset[key];
        if (value !== undefined) await setSetting(key, value, scope);
      }
      await setSetting("appearance.femboyMode", true);
    } catch (error) {
      await restore(previous);
      await removeSetting("appearance.femboyMode.previous", "user");
      throw error;
    }
  });
}

export function changeFemboyVariant(variant: FemboyVariant) {
  return serialized(async () => {
    await setSetting("appearance.femboyVariant", variant);
    if (!getSetting("appearance.femboyMode")) return;
    const key = "appearance.theme";
    const theme = variant === "night" ? "femboy-night" : "femboy";
    const backup = restorePlan(getSetting("appearance.femboyMode.previous"));
    await setSetting(key, theme);
    const scope = settingsStore.getState().workspaceScope;
    if (
      scope &&
      backup.some((item) => item.key === key && item.scope === scope)
    ) {
      await setSetting(key, theme, scope);
    }
  });
}
