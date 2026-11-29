import clay from "../../design/themes/clay.json";
import clayDark from "../../design/themes/clay-dark.json";
import femboy from "../../design/themes/femboy.json";
import femboyNight from "../../design/themes/femboy-night.json";
import ink from "../../design/themes/ink.json";
import monoDark from "../../design/themes/mono-dark.json";
import monoLight from "../../design/themes/mono-light.json";
import paper from "../../design/themes/paper.json";
import { parseTheme } from "../../design/theme";
import type { Theme } from "../../design/theme";

export const maxThemes = 50;
export const maxThemeBytes = 64 * 1024;
const embedded = [
  monoLight,
  monoDark,
  ink,
  paper,
  femboy,
  femboyNight,
  clay,
  clayDark,
];
export const builtinThemeCount = embedded.length;
const builtinIds = new Set(["auto", ...embedded.map(({ id }) => id)]);

export function themeLibrary(custom: readonly unknown[]) {
  const seen = new Set(builtinIds);
  return [
    ...embedded.map(parseTheme),
    ...custom.flatMap((value) => {
      try {
        const theme = parseTheme(value);
        if (seen.has(theme.id)) return [];
        seen.add(theme.id);
        return [theme];
      } catch {
        return [];
      }
    }),
  ];
}

export function parseThemeImport(source: string, custom: readonly Theme[]) {
  if (new TextEncoder().encode(source).length > maxThemeBytes)
    throw new Error("A theme must be 64 KiB or smaller.");
  let json: unknown;
  try {
    json = JSON.parse(source);
  } catch {
    throw new Error("Enter valid theme JSON.");
  }
  const theme = parseTheme(json);
  if (!/^[a-z0-9][a-z0-9_-]*$/i.test(theme.id))
    throw new Error(
      "Theme ID may contain only letters, numbers, hyphens and underscores.",
    );
  if (builtinIds.has(theme.id))
    throw new Error(`Theme ID “${theme.id}” belongs to a built-in theme.`);
  const replacing = custom.some(({ id }) => id === theme.id);
  if (!replacing && custom.length >= maxThemes)
    throw new Error("A maximum of 50 custom themes can be stored.");
  return { theme, replacing };
}
