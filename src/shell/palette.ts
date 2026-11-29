import { text } from "../features/voice/strings";
import { parseQuickOpen } from "../features/search/quickOpenQuery";
import { pick, pickWithQuery } from "../design/primitives/QuickPick";
import type { PickItem } from "../design/primitives/QuickPick";
import {
  lastCommandUse,
  listCommands,
  registerCommand,
  runCommand,
} from "./commands";
import { shortcut } from "./keybindings";

export interface PaletteFiles {
  fileItems(): Promise<{
    items: (PickItem<string> & { recent: boolean })[];
    truncated: boolean;
  }>;
  openPicked(path: string, query: string): void;
}

let files: PaletteFiles | undefined;
/** The active workspace's file source for the combined search palette. */
export function setPaletteFiles(source: PaletteFiles | undefined) {
  files = source;
  return () => {
    if (files === source) files = undefined;
  };
}

export const paletteGroups = ["Recent", "Commands", "Files"] as const;

function commandItems() {
  return listCommands()
    .filter(
      (command) =>
        command.when?.() !== false &&
        !command.hidden &&
        command.id !== "palette.search",
    )
    .sort((a, b) => lastCommandUse(b.id) - lastCommandUse(a.id))
    .map(({ id, title, category }) => ({
      id: `command:${id}`,
      label: `${category}: ${title}`,
      value: { kind: "command" as const, id },
      hint: shortcut(id),
      group: "Commands",
    }));
}

type Target = { kind: "command"; id: string } | { kind: "file"; path: string };

export function registerPalette() {
  const stops = [
    registerCommand({
      id: "palette.show",
      allowInTerminal: true,
      title: "Command Palette",
      category: "View",
      async run() {
        const command = await pick({
          placeholder: text("palette.placeholder"),
          items: commandItems().map((item) => ({
            ...item,
            id: item.value.id,
            value: item.value.id,
          })),
          groups: ["Commands"],
        });
        if (command) await runCommand(command);
      },
    }),
    registerCommand({
      id: "palette.search",
      allowInTerminal: true,
      title: "Search or Run a Command",
      category: "View",
      async run() {
        const source = files;
        const listed = source ? await source.fileItems() : undefined;
        const items: PickItem<Target>[] = [
          ...(listed?.items ?? []).map((item) => ({
            ...item,
            id: `file:${item.id}`,
            value: { kind: "file" as const, path: item.value },
            group: item.recent ? "Recent" : "Files",
          })),
          ...commandItems(),
        ];
        const picked = await pickWithQuery({
          placeholder: "Search files or run a command",
          items,
          groups: paletteGroups,
          emptyFilter: (item) => item.group !== "Files",
          queryText: (query) => parseQuickOpen(query).name,
          footer: listed?.truncated
            ? "Showing the first 100000 files"
            : undefined,
        });
        if (!picked) return;
        if (picked.value.kind === "command") await runCommand(picked.value.id);
        else source?.openPicked(picked.value.path, picked.query);
      },
    }),
  ];
  return () => stops.forEach((stop) => stop());
}
