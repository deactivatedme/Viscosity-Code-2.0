import { isTauri } from "@tauri-apps/api/core";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { getCurrentWebview } from "@tauri-apps/api/webview";
import ink from "./themes/ink.json";

const radii = ["radius-1", "radius-2"] as const;
type Shape = Partial<Record<(typeof radii)[number], string>>;

export interface Theme {
  schema: "viscosity-theme/1";
  id: string;
  name: string;
  type: "dark" | "light";
  colors: Record<string, string>;
  syntax: Record<string, string>;
  shape?: Shape;
  typography?: Partial<Record<"display" | "prose", "sans" | "serif">>;
  terminal: Record<string, string>;
}

function record(value: unknown): value is Record<string, unknown> {
  return value !== null && typeof value === "object" && !Array.isArray(value);
}

function palette(
  value: unknown,
  template: Record<string, string>,
  label: string,
) {
  if (!record(value)) throw new Error(`Theme ${label} must be an object`);
  const result: Record<string, string> = {};
  const probe = document.createElement("span");
  for (const key of Object.keys(template)) {
    const color = value[key];
    if (typeof color !== "string" || !color.trim())
      throw new Error(`Theme ${label}.${key} is missing or empty`);
    probe.style.color = "";
    probe.style.color = color;
    if (!probe.style.color)
      throw new Error(`Theme ${label}.${key} is not a valid color`);
    result[key] = color;
  }
  for (const key of Object.keys(value)) {
    if (!Object.hasOwn(template, key))
      throw new Error(`Unknown theme key ${label}.${key}`);
  }
  return result;
}

function parseShape(value: unknown): Shape {
  if (!record(value)) throw new Error("Theme shape must be an object");
  const result: Shape = {};
  for (const [key, radius] of Object.entries(value)) {
    if (key !== "radius-1" && key !== "radius-2")
      throw new Error(`Unknown theme key shape.${key}`);
    if (
      typeof radius !== "string" ||
      !/^(?:\d+(?:\.\d+)?|\.\d+)px$/.test(radius) ||
      Number.parseFloat(radius) > 16
    ) {
      throw new Error(
        `Theme shape.${key} must be a pixel length between 0px and 16px`,
      );
    }
    result[key] = radius;
  }
  return result;
}

function parseTypography(value: unknown): NonNullable<Theme["typography"]> {
  if (!record(value)) throw new Error("Theme typography must be an object");
  const typography: NonNullable<Theme["typography"]> = {};
  for (const [key, font] of Object.entries(value)) {
    if (
      (key !== "display" && key !== "prose") ||
      (font !== "sans" && font !== "serif")
    )
      throw new Error(`Invalid theme typography.${key}`);
    typography[key] = font;
  }
  return typography;
}

export const serifStack =
  '"Source Serif 4 Variable", "Source Serif 4", Georgia, "Times New Roman", serif';

export function parseTheme(value: unknown): Theme {
  if (!record(value) || value.schema !== "viscosity-theme/1")
    throw new Error("Expected theme schema viscosity-theme/1");
  const { schema, id, name, type } = value;
  if (typeof id !== "string" || !id.trim())
    throw new Error("Theme id is required");
  if (typeof name !== "string" || !name.trim())
    throw new Error("Theme name is required");
  if (type !== "dark" && type !== "light")
    throw new Error("Theme type must be dark or light");
  return {
    schema,
    id,
    name,
    type,
    ...(value.shape === undefined ? {} : { shape: parseShape(value.shape) }),
    ...(value.typography === undefined
      ? {}
      : { typography: parseTypography(value.typography) }),
    colors: palette(value.colors, ink.colors, "colors"),
    syntax: palette(value.syntax, ink.syntax, "syntax"),
    terminal: palette(value.terminal, ink.terminal, "terminal"),
  };
}

let activeTheme: Theme | undefined;
let surfaceOpacity: number | undefined;
const themeListeners = new Set<() => void>();

export function getTheme() {
  return activeTheme;
}

export function getSurfaceOpacity() {
  return surfaceOpacity;
}

export function subscribeTheme(listener: () => void) {
  themeListeners.add(listener);
  return () => themeListeners.delete(listener);
}

export function applyTheme(
  theme: Theme,
  opacity?: number,
  nativeTheme: Theme["type"] | null = theme.type,
) {
  if (isTauri()) {
    void getCurrentWindow().setTheme(nativeTheme).catch(console.warn);
    void getCurrentWebview()
      .setBackgroundColor(theme.colors["bg-0"])
      .catch(console.warn);
  }

  const root = document.documentElement;
  for (const [prefix, palette] of [
    ["", theme.colors],
    ["syntax-", theme.syntax],
    ["term-", theme.terminal],
  ] as const) {
    for (const [key, color] of Object.entries(palette))
      root.style.setProperty(`--vc-${prefix}${key}`, color);
  }
  for (const key of ["bg-0", "bg-1", "bg-2"] as const) {
    const solid = theme.colors[key];
    root.style.setProperty(`--vc-${key}-solid`, solid);
    if (opacity !== undefined)
      root.style.setProperty(
        `--vc-${key}`,
        `color-mix(in srgb, ${solid} ${opacity}%, transparent)`,
      );
  }
  if (opacity === undefined) delete root.dataset.background;
  else {
    root.dataset.background = "on";
    root.style.setProperty(
      "--vc-term-background",
      `color-mix(in srgb, ${theme.terminal.background} ${opacity}%, transparent)`,
    );
  }
  for (const key of radii) {
    const radius = theme.shape?.[key];
    if (radius === undefined) root.style.removeProperty(`--vc-${key}`);
    else root.style.setProperty(`--vc-${key}`, radius);
  }
  for (const key of ["display", "prose"] as const) {
    if (theme.typography?.[key] === "serif")
      root.style.setProperty(`--vc-font-${key}`, serifStack);
    else root.style.removeProperty(`--vc-font-${key}`);
  }
  if (theme.shape && Number.parseFloat(theme.shape["radius-2"] ?? "0") >= 8)
    root.style.setProperty("--vc-elev-pop", "var(--vc-elev-soft)");
  else root.style.removeProperty("--vc-elev-pop");
  root.dataset.themeType = theme.type;
  activeTheme = theme;
  surfaceOpacity = opacity;
  for (const listener of themeListeners) listener();
}
