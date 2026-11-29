// Shared terminals. The owner shares a terminal from its tab's context menu; guests see
// its output and type into it only with the `terminal` permission.
import { useShallow } from "zustand/react/shallow";
import { registerCommand } from "../../shell/commands";
import { showMenu } from "../../design/primitives/Menu";
import { showError } from "../../shell/toasts";
import type { TerminalSession } from "../terminal/TerminalSession";
import { codeshareStore } from "./store";
import { terminalWarning } from "./permissions";
import styles from "./codeshare.module.css";

let menuTarget: string | null = null;

/** The terminal tab context menu (owner while sharing). */
export function terminalTabMenu(
  ptyId: string | undefined,
  position: { x: number; y: number },
) {
  const { role, share } = codeshareStore.getState();
  if (role !== "owner" || !share || !ptyId) return false;
  menuTarget = ptyId;
  showMenu(position, [
    share.sharedTerminals.includes(ptyId)
      ? { command: "share.unshareTerminal" }
      : { command: "share.shareTerminal" },
  ]);
  return true;
}

export function linkSharedTerminals(session: TerminalSession) {
  const target = () => menuTarget ?? session.paneId ?? null;
  const toggle = async (shared: boolean) => {
    const controller = codeshareStore.getState().controller;
    const id = target();
    menuTarget = null;
    if (!controller || !id) return;
    await controller.markTerminal(id, shared);
  };
  const stops = [
    registerCommand({
      id: "share.shareTerminal",
      title: "Codeshare: Share Terminal with Guests",
      category: "Codeshare",
      when: () => codeshareStore.getState().role === "owner",
      run: () => toggle(true),
    }),
    registerCommand({
      id: "share.unshareTerminal",
      title: "Codeshare: Stop Sharing Terminal",
      category: "Codeshare",
      when: () => codeshareStore.getState().role === "owner",
      run: () => toggle(false),
    }),
    codeshareStore.subscribe((state, previous) => {
      if (
        state.role === "guest" &&
        (state.sharedTerminals !== previous.sharedTerminals ||
          state.role !== previous.role)
      )
        void session.syncShared().catch(showError);
    }),
  ];
  if (codeshareStore.getState().role === "guest")
    void session.syncShared().catch(showError);
  return () => stops.forEach((stop) => stop());
}

/** Who may type into a shared terminal, shown on its tab. */
export function TerminalShareBadge({ ptyId }: { ptyId: string | undefined }) {
  const shared = codeshareStore(
    (state) =>
      !!ptyId &&
      (state.role === "owner"
        ? !!state.share?.sharedTerminals.includes(ptyId)
        : state.role === "guest" && state.sharedTerminals.includes(ptyId)),
  );
  const typists = codeshareStore(
    useShallow((state) =>
      state.participants
        .filter(
          (item) =>
            item.connected &&
            (item.role === "owner" || item.permissions?.terminal === true),
        )
        .map((item) => item.name),
    ),
  );
  const guestCanType = codeshareStore(
    (state) => state.role === "guest" && !!state.me?.permissions?.terminal,
  );
  if (!shared) return null;
  const owner = codeshareStore.getState().role === "owner";
  const label = owner
    ? `Shared · input: ${typists.join(", ")}`
    : guestCanType
      ? "Shared · you can type"
      : "Shared · view only";
  return (
    <span
      className={styles.terminalBadge}
      data-terminal-shared=""
      title={label}
    >
      {label}
    </span>
  );
}

/** Granting terminal input to a guest asks first (shared with the participant switches). */
export { terminalWarning };
