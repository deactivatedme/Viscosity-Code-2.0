import { expect, test } from "vitest";
import { detectPlatform, titleBarState } from "./titleBarModel";

const base = {
  desktop: true,
  maximized: false,
  sidebarCollapsed: false,
  sidebarAvailable: true,
};

test("Windows and Linux get our window controls; macOS keeps traffic lights", () => {
  for (const platform of ["windows", "linux"] as const) {
    const state = titleBarState({ ...base, platform });
    expect(state.windowControls).toBe(true);
    expect(state.macInset).toBe(false);
    expect(state.dragRegion).toBe(true);
  }
  const mac = titleBarState({ ...base, platform: "macos" });
  expect(mac).toMatchObject({
    windowControls: false,
    macInset: true,
    dragRegion: true,
  });
});

test("maximize and restore swap the glyph and drop the Linux hairline", () => {
  const restored = titleBarState({ ...base, platform: "linux" });
  expect(restored).toMatchObject({ maximizeAction: "maximize", frame: true });
  const maximized = titleBarState({
    ...base,
    platform: "linux",
    maximized: true,
  });
  expect(maximized).toMatchObject({ maximizeAction: "restore", frame: false });
  // Windows draws its own border and rounding for shadowed frameless windows.
  expect(titleBarState({ ...base, platform: "windows" }).frame).toBe(false);
});

test("the browser host gets the same bar without controls or dragging", () => {
  const state = titleBarState({ ...base, platform: "windows", desktop: false });
  expect(state).toMatchObject({
    windowControls: false,
    dragRegion: false,
    frame: false,
    macInset: false,
  });
});

test("the brand moves into the bar when the sidebar is collapsed", () => {
  expect(titleBarState({ ...base, platform: "linux" }).brandInBar).toBe(false);
  expect(
    titleBarState({ ...base, platform: "linux", sidebarCollapsed: true })
      .brandInBar,
  ).toBe(true);
  const none = titleBarState({
    ...base,
    platform: "linux",
    sidebarAvailable: false,
  });
  expect(none).toMatchObject({ brandInBar: true, sidebarToggle: false });
});

test("platform detection reads the webview user agent", () => {
  expect(
    detectPlatform("Mozilla/5.0 (Windows NT 10.0; Win64; x64) Edg/131"),
  ).toBe("windows");
  expect(
    detectPlatform("Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7)"),
  ).toBe("macos");
  expect(detectPlatform("Mozilla/5.0 (X11; Linux x86_64)")).toBe("linux");
});
