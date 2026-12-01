import {
  contributedBindings,
  extensions,
} from "../features/extensions/contributions";
import { listCommands, runCommand } from "./commands";
import { menuIsOpen } from "../design/primitives/Menu";
import { getContext } from "./contexts";
import { getSetting, useSetting } from "../features/settings/settingsStore";
import { mergeBindings, platformChord } from "./keybindingOverrides";

export const keybindings = new Map([
  ["Mod+Shift+A", "view.showAgents"],
  ["Mod+Alt+D", "dashboard.open"],
  ["Mod+Alt+B", "view.toggleAgentPanel"],
  ["Mod+Enter", "agents.allowPermission"],
  ["Mod+Backspace", "agents.denyPermission"],
  ["Mod+Shift+E", "view.showExplorer"],
  ["Mod+Shift+F", "search.focus"],
  ["Ctrl+Shift+G", "view.showSourceControl"],
  ["F4", "search.nextResult"],
  ["Shift+F4", "search.previousResult"],
  ["Mod+P", "workspace.quickOpen"],
  ["Ctrl+G", "editor.gotoLine"],
  ["Mod+,", "settings.open"],
  ["Mod+O", "workspace.openFolder"],
  ["F2", "explorer.rename"],
  ["Ctrl+T", "workspace.gotoSymbol"],
  ["Ctrl+Shift+O", "editor.gotoSymbol"],
  ["Delete", "explorer.delete"],
  ["Mod+X", "explorer.cut"],
  ["Mod+C", "explorer.copy"],
  ["Mod+V", "explorer.paste"],
  ["Mod+Shift+.", "editor.focusBreadcrumbs"],
  ["Mod+Shift+V", "markdown.openPreview"],
  ["Mod+Alt+V", "markdown.openPreviewToSide"],
  ["Mod+B", "view.toggleSidebar"],
  ["Mod+Shift+P", "palette.show"],
  ["Mod+K", "palette.search"],
  ["F1", "palette.show"],
  ["Mod+S", "file.save"],
  ["Mod+Alt+S", "file.saveAll"],
  ["Mod+W", "editor.closeTab"],
  ["Mod+Shift+T", "editor.reopenClosedTab"],
  ["Ctrl+Tab", "editor.nextTab"],
  ["Ctrl+Shift+Tab", "editor.previousTab"],
  ["Mod+\\", "editor.splitRight"],
  ["Mod+1", "editor.focusGroup1"],
  ["Mod+2", "editor.focusGroup2"],
  ["Mod+3", "editor.focusGroup3"],
  ["Alt+Shift+F", "editor.format"],
  ["Mod+J", "view.togglePanel"],
  ["Ctrl+`", "terminal.toggle"],
  ["Ctrl+Shift+`", "terminal.new"],
  ["Mod+Shift+5", "terminal.split"],
  ["Ctrl+Shift+C", "terminal.copy"],
  ["Ctrl+Shift+V", "terminal.paste"],
]);

export function bindingsForLayout(mode: "chat" | "ide") {
  return mode === "chat"
    ? new Map(keybindings)
        .set("Mod+Alt+B", "view.toggleWorkbench")
        .set("Mod+Shift+N", "agents.newChat")
    : keybindings;
}
export function isMac() {
  return /Mac|iPhone|iPad/.test(navigator.platform);
}

export function normalizeChord(
  event: Pick<
    KeyboardEvent,
    "key" | "ctrlKey" | "metaKey" | "shiftKey" | "altKey"
  >,
  mac: boolean,
): string {
  const modifiers = [];
  if (mac ? event.metaKey : event.ctrlKey) modifiers.push("Mod");
  if (mac ? event.ctrlKey : event.metaKey)
    modifiers.push(mac ? "Ctrl" : "Meta");
  if (event.altKey) modifiers.push("Alt");
  if (event.shiftKey) modifiers.push("Shift");
  modifiers.push(event.key.length === 1 ? event.key.toUpperCase() : event.key);
  return modifiers.join("+");
}

export function formatChord(chord: string, mac = isMac()) {
  return platformChord(chord, mac);
}

export function shortcut(id: string) {
  const binding = mergeBindings(
    bindingsForLayout(getSetting("layout.mode")),
    getSetting("keybindings.overrides"),
    contributedBindings(),
  ).find((item) => item.id === id);
  return binding && formatChord(binding.chord);
}

export function useShortcut(id: string) {
  const overrides = useSetting("keybindings.overrides");
  const manifests = extensions((state) => state.manifests);
  const binding = mergeBindings(
    bindingsForLayout(useSetting("layout.mode")),
    overrides,
    contributedBindings(manifests),
  ).find((item) => item.id === id);
  return binding && formatChord(binding.chord);
}

export function eventChord(event: KeyboardEvent, mac = isMac()) {
  let key = event.key;
  if (event.code === "Backquote" || (event.ctrlKey && key === "~")) key = "`";
  if (event.code === "Digit5" && event.shiftKey) key = "5";
  if (event.shiftKey && (event.code === "Period" || key === ">")) key = ".";
  return normalizeChord(
    {
      key,
      ctrlKey: event.ctrlKey,
      metaKey: event.metaKey,
      shiftKey: event.shiftKey,
      altKey: event.altKey,
    },
    mac,
  );
}

function keyCommand(event: KeyboardEvent, mac: boolean, terminal: boolean) {
  if (
    event.defaultPrevented ||
    menuIsOpen() ||
    getContext("recordingKeybinding") ||
    event.isComposing ||
    event.repeat ||
    document.querySelector("dialog[data-app-modal][open]")
  )
    return;
  const chord = platformChord(eventChord(event, mac), mac).toLowerCase();
  const binding = mergeBindings(
    bindingsForLayout(getSetting("layout.mode")),
    getSetting("keybindings.overrides"),
    contributedBindings(),
  );
  const commands = listCommands();
  for (const candidate of binding) {
    if (platformChord(candidate.chord, mac).toLowerCase() !== chord) continue;
    if (
      candidate.id.startsWith("explorer.") &&
      (!getContext("explorerFocus") ||
        (event.target instanceof HTMLElement &&
          event.target.closest("input,textarea,[contenteditable=true]")))
    )
      continue;
    const command = commands.find((item) => item.id === candidate.id);
    if (
      command &&
      (!terminal || command.allowInTerminal) &&
      command.when?.() !== false
    )
      return command;
  }
}

export function terminalHandlesKey(event: KeyboardEvent, mac = isMac()) {
  return !keyCommand(event, mac, true);
}

export function installKeybindings(mac = isMac()) {
  function onKeyDown(event: KeyboardEvent) {
    const command = keyCommand(event, mac, getContext("terminalFocus"));
    if (!command) return;
    event.preventDefault();
    event.stopPropagation();
    void runCommand(command.id);
  }
  window.addEventListener("keydown", onKeyDown, true);
  return () => window.removeEventListener("keydown", onKeyDown, true);
}
