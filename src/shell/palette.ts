import { text } from "../features/voice/strings";
import { pick } from "../design/primitives/QuickPick";
import {
  lastCommandUse,
  listCommands,
  registerCommand,
  runCommand,
} from "./commands";
import { shortcut } from "./keybindings";

export function registerPalette() {
  return registerCommand({
    id: "palette.show",
    allowInTerminal: true,
    title: "Command Palette",
    category: "View",
    async run() {
      const items = listCommands()
        .filter((command) => command.when?.() !== false && !command.hidden)
        .sort((a, b) => lastCommandUse(b.id) - lastCommandUse(a.id))
        .map(({ id, title, category }) => ({
          id,
          label: `${category}: ${title}`,
          value: id,
          hint: shortcut(id),
        }));
      const command = await pick({
        placeholder: text("palette.placeholder"),
        items,
      });
      if (command) await runCommand(command);
    },
  });
}
