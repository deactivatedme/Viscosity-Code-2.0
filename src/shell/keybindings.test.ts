// @vitest-environment jsdom
import { getContext, setContext } from "./contexts";
import { terminalHandlesKey } from "./keybindings";
import { expect, test, vi } from "vitest";
import { registerCommand } from "./commands";
import { installKeybindings, normalizeChord } from "./keybindings";

test("normalizes Mod and additional modifiers per platform", () => {
  expect(
    normalizeChord(
      new KeyboardEvent("keydown", { key: "o", ctrlKey: true }),
      false,
    ),
  ).toBe("Mod+O");
  expect(
    normalizeChord(
      new KeyboardEvent("keydown", {
        key: "O",
        metaKey: true,
        altKey: true,
        shiftKey: true,
      }),
      true,
    ),
  ).toBe("Mod+Alt+Shift+O");
  expect(
    normalizeChord(
      new KeyboardEvent("keydown", { key: "b", ctrlKey: true }),
      true,
    ),
  ).toBe("Ctrl+B");
});

test("dispatches an enabled command and ignores a disabled command", () => {
  let enabled = false;
  const run = vi.fn();
  const dispose = registerCommand({
    category: "Workspace",
    id: "workspace.openFolder",
    title: "Open Folder",
    when: () => enabled,
    run,
  });
  const unbind = installKeybindings(false);
  const press = () =>
    window.dispatchEvent(
      new KeyboardEvent("keydown", {
        key: "o",
        ctrlKey: true,
        cancelable: true,
      }),
    );
  try {
    expect(press()).toBe(true);
    expect(run).not.toHaveBeenCalled();
    enabled = true;
    expect(press()).toBe(false);
    expect(run).toHaveBeenCalledOnce();
  } finally {
    unbind();
    dispose();
  }
});

test("terminal focus reserves shell chords while forwarding opted-in commands", () => {
  const editor = vi.fn();
  const palette = vi.fn();
  const dispose = [
    registerCommand({
      id: "editor.closeTab",
      title: "Close Tab",
      category: "Editor",
      run: editor,
      when: () => getContext("editorFocus"),
    }),
    registerCommand({
      id: "palette.show",
      title: "Command Palette",
      category: "View",
      allowInTerminal: true,
      run: palette,
    }),
    installKeybindings(false),
  ];
  const press = (key: string, shiftKey = false) => {
    const event = new KeyboardEvent("keydown", {
      key,
      shiftKey,
      ctrlKey: true,
      cancelable: true,
    });
    const xterm = terminalHandlesKey(event, false);
    return { xterm, app: !window.dispatchEvent(event) };
  };
  try {
    setContext("terminalFocus", true);
    setContext("editorFocus", true);
    for (const key of ["w", "p", "r", "c", "ArrowLeft"])
      expect(press(key)).toEqual({ xterm: true, app: false });
    expect(press("P", true)).toEqual({ xterm: false, app: true });
    expect(palette).toHaveBeenCalledOnce();
    expect(editor).not.toHaveBeenCalled();
    setContext("terminalFocus", false);
    expect(press("w").app).toBe(true);
    expect(editor).toHaveBeenCalledOnce();
    setContext("editorFocus", false);
    expect(press("w").app).toBe(false);
  } finally {
    setContext("terminalFocus", false);
    setContext("editorFocus", false);
    dispose.forEach((stop) => stop());
  }
});
