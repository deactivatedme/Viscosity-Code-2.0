import { expect, test } from "vitest";
import { femboyPreset, restorePlan, snapshotPreset } from "./femboyPreset";

test("preset picks light/night and sorted wallpaper refs without touching absent wallpaper settings", () => {
  expect(femboyPreset("light", [])).toEqual({
    "appearance.theme": "femboy",
    "background.animation": "petals",
    "background.wallpaperOffsetX": 16,
    "background.surfaceOpacity": 80,
    "appearance.voice": "femboy",
    "agents.defaultPersona": "femboy",
  });
  expect(
    femboyPreset("night", ["femboy/03", "unknown", "femboy/01"]),
  ).toMatchObject({
    "appearance.theme": "femboy-night",
    "background.wallpaper": "slideshow",
    "background.slideshow": ["builtin:femboy/01", "builtin:femboy/03"],
  });
  expect(femboyPreset("light", ["femboy/01"])["background.wallpaper"]).toBe(
    "builtin:femboy/01",
  );
});

test("restore preserves exact values, explicit unset state and workspace overrides", () => {
  const snapshot = snapshotPreset(
    femboyPreset("light", []),
    {
      "appearance.theme": "paper",
      "background.wallpaper": "user:original",
      "appearance.voice": "unset",
    },
    { scope: "workspace:test", values: { "appearance.theme": "ink" } },
  );
  expect(snapshot).toContainEqual({
    key: "appearance.theme",
    scope: "user",
    value: "paper",
  });
  expect(snapshot).toContainEqual({
    key: "appearance.theme",
    scope: "workspace:test",
    value: "ink",
  });
  expect(snapshot).toContainEqual({
    key: "background.animation",
    scope: "user",
    unset: true,
  });
  expect(snapshot).toContainEqual({
    key: "appearance.voice",
    scope: "user",
    value: "unset",
  });
  expect(snapshot.some(({ key }) => key === "background.wallpaper")).toBe(
    false,
  );
  expect(
    restorePlan([
      ...snapshot,
      { key: "unrelated", scope: "user", value: "blocked" },
    ]),
  ).toEqual(snapshot);
});
