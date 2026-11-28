import { confirm } from "../../design/primitives/Dialog";
import { parseTheme } from "../../design/theme";
import { getSetting, setSetting } from "../settings/settingsStore";
import { builtinVoices, customVoices, parseVoice } from "../voice/strings";
import { builtinThemeCount, themeLibrary } from "../settings/themeLibrary";
import type { Theme } from "../../design/theme";
import type { Voice } from "../voice/strings";

type Portable = Theme | Voice;

export async function saveCustom(
  value: Portable,
  mode: "share" | "replace" = "share",
) {
  const theme = value.schema === "viscosity-theme/1";
  const key = theme ? "appearance.customThemes" : "appearance.customVoices";
  const stored = getSetting(key);
  const builtins = theme
    ? [{ id: "auto" }, ...themeLibrary([])]
    : [{ id: "default" }, ...builtinVoices];
  const custom = theme
    ? themeLibrary(stored).slice(builtinThemeCount)
    : customVoices(stored);
  let item = theme ? parseTheme(value) : parseVoice(value);
  if (!/^[a-z0-9][a-z0-9_-]{0,63}$/i.test(item.id))
    throw Error(
      "ID must use letters, numbers, hyphens, or underscores and be at most 64 characters.",
    );
  if (new TextEncoder().encode(JSON.stringify(item)).length > 64 * 1024)
    throw Error(
      `A custom ${theme ? "theme" : "voice"} must be 64 KiB or smaller.`,
    );
  const builtin = builtins.some(({ id }) => id === item.id);
  const exists = custom.some(({ id }) => id === item.id);
  let replacing = false;
  if (builtin || exists) {
    const result = await confirm({
      title: `${item.name} already exists`,
      body: builtin
        ? "This ID belongs to a built-in item. Import a custom copy with a new ID."
        : "Choose whether to replace the existing custom item or keep both.",
      cancelId: "cancel",
      actions: [
        ...(!builtin
          ? [{ id: "replace", label: "Replace", variant: "primary" as const }]
          : []),
        ...(builtin || mode === "share"
          ? [{ id: "both", label: "Keep Both" }]
          : []),
        { id: "cancel", label: "Cancel" },
      ],
    });
    if (result === "cancel") return;
    replacing = result === "replace";
    if (!replacing) {
      const ids = new Set([...builtins, ...custom].map(({ id }) => id));
      const stem = item.id.slice(0, 49) + "-imported";
      let id = stem,
        n = 2;
      while (ids.has(id)) id = `${stem}-${n++}`;
      item = { ...item, id, name: `${item.name} (imported)` };
    }
  }
  if (!replacing && custom.length >= 50)
    throw Error(
      `A maximum of 50 custom ${theme ? "themes" : "voices"} can be stored.`,
    );
  if (new TextEncoder().encode(JSON.stringify(item)).length > 64 * 1024)
    throw Error("The imported item exceeds 64 KiB after renaming.");
  await setSetting(
    key,
    (replacing
      ? custom.map((entry) => (entry.id === item.id ? item : entry))
      : [...custom, item]
    ).map((entry) => ({ ...entry })),
  );
  return item;
}
