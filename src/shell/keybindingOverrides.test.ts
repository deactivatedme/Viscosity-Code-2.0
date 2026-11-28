import { expect, test } from "vitest";
import {
  bindingConflicts,
  mergeBindings,
  platformChord,
} from "./keybindingOverrides";

test("overrides replace all defaults and null removes a binding", () => {
  const defaults = new Map([
    ["Mod+K", "first"],
    ["F1", "first"],
    ["Mod+P", "second"],
    ["Mod+J", "third"],
  ]);
  const result = mergeBindings(defaults, { first: "Ctrl+Alt+P", second: null });
  expect(result).toEqual([
    { id: "first", chord: "Ctrl+Alt+P", source: "User" },
    { id: "third", chord: "Mod+J", source: "Default" },
  ]);
  expect(platformChord("Mod+J", true)).toBe("Cmd+J");
});

test("finds conflicts in the platform-effective chords", () => {
  const result = mergeBindings(new Map([["Mod+B", "default"]]), {
    custom: "Ctrl+B",
  });
  expect(bindingConflicts(result, "custom", "Ctrl+B", false)).toEqual([
    "default",
  ]);
  expect(bindingConflicts(result, "custom", "Ctrl+B", true)).toEqual([]);
});
