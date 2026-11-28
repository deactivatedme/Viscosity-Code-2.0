import { expect, test, vi } from "vitest";
import { parseVoice, resolveText } from "./strings";

test("invalid overrides are dropped while valid reserved agent strings survive", () => {
  const warn = vi.spyOn(console, "warn").mockImplementation(() => {});
  try {
    const voice = parseVoice({
      schema: "viscosity-voice/1",
      id: "test",
      name: "Test",
      strings: {
        "unknown.id": "drop me",
        "editor.empty": "{unknown}",
        "editor.dialog.unsaved.title": "Keep {name}?",
        "agents.empty": "Hello",
      },
    });
    expect(voice.strings).toEqual({
      "editor.dialog.unsaved.title": "Keep {name}?",
      "agents.empty": "Hello",
    });
    expect(warn).toHaveBeenCalledWith(expect.stringContaining("unknown.id"));
    expect(warn).toHaveBeenCalledWith(expect.stringContaining("editor.empty"));
  } finally {
    warn.mockRestore();
  }
});

test("resolves defaults, the built-in voice, and parameters", () => {
  expect(resolveText("default", "editor.empty")).toBe("No file open");
  expect(resolveText("unknown", "palette.placeholder")).toBe("Type a command");
  expect(
    resolveText("femboy", "editor.dialog.unsaved.title", { name: "x.ts" }),
  ).toContain("x.ts");
  expect(resolveText("femboy", "agents.newChat")).toBe("New Chat~ ♡");
});
