export type WindowPlatform = "windows" | "linux" | "macos" | "other";

export function detectPlatform(
  agent = typeof navigator === "undefined" ? "" : navigator.userAgent,
): WindowPlatform {
  if (/Windows/i.test(agent)) return "windows";
  if (/Macintosh|Mac OS X/i.test(agent)) return "macos";
  if (/Linux|X11/i.test(agent)) return "linux";
  return "other";
}

export interface TitleBarInput {
  platform: WindowPlatform;
  /** Running inside the desktop shell (not the browser / ws host). */
  desktop: boolean;
  maximized: boolean;
  sidebarCollapsed: boolean;
  /** Whether there is a sidebar the toggle can show or hide. */
  sidebarAvailable: boolean;
}

export interface TitleBarState {
  /** Our Minimize / Maximize / Close buttons (Windows and Linux desktop only). */
  windowControls: boolean;
  /** Which glyph the maximize button shows. */
  maximizeAction: "maximize" | "restore";
  /** Space reserved on the left for the native macOS traffic lights. */
  macInset: boolean;
  /** Mark and product name next to the toggle (the collapsed sidebar has none). */
  brandInBar: boolean;
  /** The bar drags the window (desktop only). */
  dragRegion: boolean;
  /** Hairline frame around a frameless, restored window. */
  frame: boolean;
  sidebarToggle: boolean;
}

export function titleBarState(input: TitleBarInput): TitleBarState {
  const frameless =
    input.desktop &&
    (input.platform === "windows" || input.platform === "linux");
  return {
    windowControls: frameless,
    maximizeAction: input.maximized ? "restore" : "maximize",
    macInset: input.desktop && input.platform === "macos",
    brandInBar: input.sidebarCollapsed || !input.sidebarAvailable,
    dragRegion: input.desktop,
    // Windows draws its own 1px border and rounded corners for shadowed undecorated
    // windows; Linux (no compositor shadow) gets our hairline instead.
    frame: frameless && input.platform === "linux" && !input.maximized,
    sidebarToggle: input.sidebarAvailable,
  };
}
