import type { JsonValue } from "../../protocol/generated/serde_json/JsonValue";
import type { Scope } from "./settingsStore";
import type { SettingValue } from "./registry";

export type FemboyVariant = "light" | "night";
const keys = [
  "appearance.theme",
  "background.animation",
  "background.wallpaper",
  "background.slideshow",
  "background.wallpaperOffsetX",
  "background.surfaceOpacity",
  "appearance.voice",
  "agents.defaultPersona",
] as const;
export type PresetKey = (typeof keys)[number];
type Preset = Partial<{ [K in PresetKey]: SettingValue<K> }>;
export type SavedSetting = { key: PresetKey; scope: Scope } & (
  { unset: true } | { value: JsonValue }
);
type Values = Record<string, JsonValue | undefined>;

export function femboyPreset(
  variant: FemboyVariant,
  builtinWallpaperKeys: readonly string[],
): Preset {
  const refs = [
    ...new Set(builtinWallpaperKeys.filter((key) => key.startsWith("femboy/"))),
  ]
    .sort()
    .map((key) => `builtin:${key}`);
  return {
    "appearance.theme": variant === "night" ? "femboy-night" : "femboy",
    "background.animation": "petals",
    "background.wallpaperOffsetX": 16,
    "background.surfaceOpacity": 80,
    "appearance.voice": "femboy",
    "agents.defaultPersona": "femboy",
    ...(refs.length
      ? {
          "background.slideshow": refs,
          "background.wallpaper": refs.length === 1 ? refs[0] : "slideshow",
        }
      : {}),
  };
}

export function snapshotPreset(
  preset: Preset,
  user: Values,
  workspace?: { scope: Scope; values: Values },
): SavedSetting[] {
  const backup: SavedSetting[] = [];
  for (const key of keys) {
    if (!Object.hasOwn(preset, key)) continue;
    const value = user[key];
    backup.push(
      value === undefined
        ? { key, scope: "user", unset: true }
        : { key, scope: "user", value },
    );
    if (key.startsWith("background.") || !workspace) continue;
    const override = workspace.values[key];
    if (override !== undefined)
      backup.push({ key, scope: workspace.scope, value: override });
  }
  return backup;
}

export function restorePlan(value: JsonValue[]): SavedSetting[] {
  return value.flatMap((entry) => {
    if (!entry || typeof entry !== "object" || Array.isArray(entry)) return [];
    const { key, scope, unset } = entry;
    if (
      typeof key !== "string" ||
      !keys.some((candidate) => candidate === key) ||
      typeof scope !== "string" ||
      (scope !== "user" && !scope.startsWith("workspace:"))
    )
      return [];
    if (key.startsWith("background.") && scope !== "user") return [];
    if (unset === true) return [{ key, scope, unset: true } as SavedSetting];
    return Object.hasOwn(entry, "value")
      ? [{ key, scope, value: entry.value } as SavedSetting]
      : [];
  });
}
