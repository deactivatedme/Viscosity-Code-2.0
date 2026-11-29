// Guest: the persistent "Codeshare · <host>" indicator with Leave Session.
import { useEffect } from "react";
import { Users } from "lucide-react";
import { showMenu } from "../../design/primitives/Menu";
import { registerCommand } from "../../shell/commands";
import { codeshareStore } from "./store";
import styles from "./codeshare.module.css";

export const guestActions: { leave?: () => Promise<void> } = {};

export function GuestIndicator() {
  const hostName = codeshareStore((state) => state.hostName);
  useEffect(
    () =>
      registerCommand({
        id: "share.leave",
        title: "Codeshare: Leave Session",
        category: "Codeshare",
        when: () => codeshareStore.getState().role === "guest",
        run: () => guestActions.leave?.(),
      }),
    [],
  );
  return (
    <button
      type="button"
      className={styles.guest}
      aria-label={`Codeshare with ${hostName ?? "host"}`}
      onClick={(event) => {
        const rect = event.currentTarget.getBoundingClientRect();
        showMenu({ x: rect.right, y: rect.bottom }, [
          { command: "share.leave", label: "Leave Session" },
        ]);
      }}
    >
      <Users size={13} aria-hidden="true" />
      Codeshare · {hostName ?? "Unavailable"}
    </button>
  );
}
