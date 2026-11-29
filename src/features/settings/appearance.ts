import { contributed, extensions } from "../extensions/contributions";
import { applyTheme } from "../../design/theme";
import type { Theme } from "../../design/theme";
import { getSetting, settingsStore } from "./settingsStore";
import { themeLibrary } from "./themeLibrary";

export function accentForeground(value: string) {
  const digits = value.slice(1);
  const hex =
    digits.length === 3
      ? Array.from(digits, (digit) => digit.repeat(2)).join("")
      : digits;
  const [r, g, b] = [0, 2, 4].map((offset) => {
    const channel = Number.parseInt(hex.slice(offset, offset + 2), 16) / 255;
    return channel <= 0.04045
      ? channel / 12.92
      : ((channel + 0.055) / 1.055) ** 2.4;
  });
  const luminance = 0.2126 * r + 0.7152 * g + 0.0722 * b;
  return (luminance + 0.05) / 0.05 >= 1.05 / (luminance + 0.05)
    ? "#000000"
    : "#ffffff";
}

export function applyInterfaceAppearance(
  root: HTMLElement,
  {
    font,
    size,
    density,
    motion,
  }: {
    font: string;
    size: number;
    density: string;
    motion: string;
  },
) {
  if (font.trim()) root.style.setProperty("--vc-font-ui", font);
  else root.style.removeProperty("--vc-font-ui");
  for (const [name, delta] of [
    ["xs", -2],
    ["sm", -1],
    ["md", 0],
    ["lg", 2],
    ["xl", 7],
  ] as const) {
    root.style.setProperty(`--vc-text-${name}`, `${size + delta}px`);
  }
  root.dataset.density = density;
  if (motion === "system") delete root.dataset.motion;
  else root.dataset.motion = motion;
}

export function resolveThemeId(id: string, dark: boolean) {
  return id === "auto" ? (dark ? "clay-dark" : "clay") : id;
}

export function connectAppearance() {
  const scheme =
    typeof matchMedia === "function"
      ? matchMedia("(prefers-color-scheme: dark)")
      : undefined;
  let lastTheme: Theme | undefined;
  let lastAuto: boolean | undefined;
  let lastAccent: string | undefined;
  let lastOpacity: number | undefined;
  let lastCustom: unknown;
  let lastExtensions: unknown;
  let themes: Theme[] = [];
  function update() {
    const custom = getSetting("appearance.customThemes");
    const manifests = extensions.getState().manifests;
    if (custom !== lastCustom || manifests !== lastExtensions) {
      themes = themeLibrary([
        ...custom,
        ...contributed(manifests, "themes").map(({ item }) => item),
      ]);
      lastExtensions = manifests;
      lastCustom = custom;
    }
    const themeId = getSetting("appearance.theme");
    const auto = themeId === "auto";
    const selected =
      themes.find(
        ({ id }) => id === resolveThemeId(themeId, scheme?.matches ?? false),
      ) ?? themes[0];
    const accent = getSetting("appearance.accent");
    const background =
      getSetting("background.animation") !== "none" ||
      !!getSetting("background.wallpaper");
    const opacity = background
      ? getSetting("background.surfaceOpacity")
      : undefined;
    if (
      selected !== lastTheme ||
      auto !== lastAuto ||
      accent !== lastAccent ||
      opacity !== lastOpacity
    ) {
      applyTheme(
        accent
          ? {
              ...selected,
              colors: {
                ...selected.colors,
                accent,
                "accent-fg": accentForeground(accent),
              },
            }
          : selected,
        opacity,
        auto ? null : selected.type,
      );
      lastAuto = auto;
      lastTheme = selected;
      lastAccent = accent;
      lastOpacity = opacity;
    }
    applyInterfaceAppearance(document.documentElement, {
      font: getSetting("appearance.uiFontFamily"),
      size: getSetting("appearance.uiFontSize"),
      density: getSetting("appearance.density"),
      motion: getSetting("appearance.motion"),
    });
  }
  update();
  const stop = settingsStore.subscribe(update);
  const stopExtensions = extensions.subscribe(update);
  scheme?.addEventListener("change", update);
  return () => {
    stop();
    stopExtensions();
    scheme?.removeEventListener("change", update);
  };
}
