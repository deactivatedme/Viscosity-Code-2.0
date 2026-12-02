import { registerCommand } from "../../shell/commands";
import type { Command } from "../../shell/commands";
import { showError } from "../../shell/toasts";
import type { TerminalSession } from "./TerminalSession";

export function registerTerminalCommands(
  current: () => TerminalSession | undefined,
) {
  const pane = () => !!current()?.paneId;
  const view = () => !!current()?.activeView;
  const commands: Command[] = [
    {
      id: "view.togglePanel",
      title: "Toggle Panel",
      category: "View",
      allowInTerminal: true,
      run() {
        current()?.togglePanel();
      },
    },
    {
      id: "terminal.toggle",
      title: "Toggle Terminal",
      category: "Terminal",
      allowInTerminal: true,
      async run() {
        await current()?.toggleTerminal();
      },
    },
    {
      id: "terminal.new",
      title: "New Terminal",
      category: "Terminal",
      allowInTerminal: true,
      async run() {
        await current()?.spawn();
      },
    },
    {
      id: "terminal.newWithShell",
      title: "Choose Shell",
      category: "Terminal",
      async run() {
        await current()?.chooseShell();
      },
    },
    {
      id: "terminal.split",
      title: "Split Terminal",
      category: "Terminal",
      allowInTerminal: true,
      when: pane,
      async run() {
        await current()?.spawn(undefined, true);
      },
    },
    {
      id: "terminal.kill",
      title: "Kill Terminal",
      category: "Terminal",
      when: pane,
      async run() {
        const session = current();
        if (session?.paneId) await session.closePane(session.paneId);
      },
    },
    ...(
      [
        ["interrupt", "Send Interrupt (SIGINT) to Foreground Process"],
        ["terminate", "Send Terminate (SIGTERM) to Foreground Process"],
        ["hangup", "Send Hangup (SIGHUP) to Foreground Process"],
        ["kill", "Send Kill (SIGKILL) to Foreground Process"],
      ] as const
    ).map(([signal, title]): Command => ({
      id: `terminal.signal.${signal}`,
      title,
      category: "Terminal",
      when: pane,
      async run() {
        await current()?.signal(signal);
      },
    })),
    {
      id: "terminal.clear",
      title: "Clear Terminal",
      category: "Terminal",
      when: view,
      run() {
        current()?.activeView?.clear();
      },
    },
    {
      id: "terminal.rename",
      title: "Rename Terminal",
      category: "Terminal",
      when: pane,
      run() {
        const session = current();
        session?.show(true, false);
        session?.startRename();
      },
    },
    {
      id: "terminal.next",
      title: "Next Terminal",
      category: "Terminal",
      when: pane,
      run() {
        current()?.cycle(1);
      },
    },
    {
      id: "terminal.previous",
      title: "Previous Terminal",
      category: "Terminal",
      when: pane,
      run() {
        current()?.cycle(-1);
      },
    },
    {
      id: "terminal.copy",
      title: "Copy Selection",
      category: "Terminal",
      allowInTerminal: true,
      when: view,
      async run() {
        await current()?.activeView?.copy();
      },
    },
    {
      id: "terminal.paste",
      title: "Paste",
      category: "Terminal",
      allowInTerminal: true,
      when: view,
      async run() {
        await current()?.activeView?.paste();
      },
    },
    {
      id: "terminal.hidePanel",
      title: "Close Panel",
      category: "Terminal",
      hidden: true,
      run() {
        current()?.show(false);
      },
    },
  ];
  const dispose = commands.map((command) =>
    registerCommand({
      ...command,
      when: () => !!current() && (command.when?.() ?? true),
      async run() {
        try {
          await command.run();
        } catch (error) {
          showError(error);
        }
      },
    }),
  );
  return () => dispose.forEach((stop) => stop());
}
