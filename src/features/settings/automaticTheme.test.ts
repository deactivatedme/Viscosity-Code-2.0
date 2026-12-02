// @vitest-environment jsdom
import { expect, test, vi } from "vitest";
import { connectAppearance, resolveThemeId } from "./appearance";
import { settingsStore } from "./settingsStore";

test("automatic appearance follows live system changes and preserves explicit themes", () => {
  expect(resolveThemeId("auto", false)).toBe("mono-light");
  expect(resolveThemeId("auto", true)).toBe("mono-dark");
  const scheme = new EventTarget() as EventTarget & { matches: boolean };
  scheme.matches = false;
  vi.stubGlobal("matchMedia", () => scheme);
  const root = document.documentElement;
  const previous = settingsStore.getState();
  // A new profile has no stored theme: it starts dark whatever the system prefers.
  settingsStore.setState({ user: {}, workspace: {} });
  const stop = connectAppearance();
  try {
    expect(root.style.getPropertyValue("--vc-bg-0")).toBe("#0b0b0b");
    settingsStore.setState({ user: { "appearance.theme": "auto" } });
    expect(root.style.getPropertyValue("--vc-bg-0")).toBe("#ffffff");
    scheme.matches = true;
    scheme.dispatchEvent(new Event("change"));
    expect(root.style.getPropertyValue("--vc-bg-0")).toBe("#0b0b0b");
    settingsStore.setState({ user: { "appearance.theme": "ink" } });
    const ink = root.style.getPropertyValue("--vc-bg-0");
    scheme.matches = false;
    scheme.dispatchEvent(new Event("change"));
    expect(root.style.getPropertyValue("--vc-bg-0")).toBe(ink);
    expect(root.style.getPropertyValue("--vc-font-display")).toBe("");
  } finally {
    stop();
    settingsStore.setState(previous);
    vi.unstubAllGlobals();
  }
});
