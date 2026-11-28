export interface Command {
  id: string;
  title: string;
  category: string;
  hidden?: boolean;
  allowInTerminal?: boolean;
  run(): void | Promise<void>;
  when?(): boolean;
}

const commands = new Map<string, Command>();
const recent = new Map<string, number>();
let sequence = 0;

export function lastCommandUse(id: string) {
  return recent.get(id) ?? 0;
}

export function registerCommand(command: Command): () => void {
  if (!command.category?.trim())
    throw new Error(`Missing command category: ${command.id}`);
  commands.set(command.id, command);
  return () => {
    if (commands.get(command.id) === command) commands.delete(command.id);
  };
}

export function runCommand(id: string): void | Promise<void> {
  const command = commands.get(id);
  if (command && (command.when?.() ?? true)) {
    if (!command.hidden && command.id !== "palette.show")
      recent.set(id, ++sequence);
    return command.run();
  }
}

export function listCommands(): Command[] {
  return Array.from(commands.values());
}
