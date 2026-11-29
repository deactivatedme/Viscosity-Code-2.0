// Codeshare in the title bar: participant avatars (owner and guest), the share control
// (owner), and the persistent "Codeshare · <host>" indicator (guest).
import { useRef, useState } from "react";
import { useShallow } from "zustand/react/shallow";
import { Popover } from "../../design/primitives/Popover";
import { Button } from "../../design/primitives/controls";
import { Switch } from "../../design/primitives/settingsControls";
import { confirm } from "../../design/primitives/Dialog";
import { showError } from "../../shell/toasts";
import type { ShareParticipant } from "../../protocol/generated/ShareParticipant";
import type { SharePermissions } from "../../protocol/generated/SharePermissions";
import { codeshareStore } from "./store";
import { jumpToParticipant } from "./editorLink";
import { PERMISSIONS, terminalWarning } from "./permissions";
import { ShareControl } from "./ShareControl";
import { GuestIndicator } from "./GuestIndicator";
import { JoinDialog, useJoinCommand } from "./JoinDialog";
import { ChatPanel } from "./ChatPanel";
import styles from "./codeshare.module.css";

function fileLabel(path: string | undefined, root: string | null) {
  if (!path) return "No file open";
  const relative =
    root && path.startsWith(root) ? path.slice(root.length + 1) : path;
  return relative || path;
}

export function Avatar({
  participant,
  size = "md",
}: {
  participant: Pick<ShareParticipant, "name" | "colour">;
  size?: "sm" | "md";
}) {
  const colour = Math.min(4, Math.max(1, participant.colour));
  return (
    <span
      className={`${styles.avatar} ${styles[`colour${colour}`]} ${size === "sm" ? styles.small : ""}`}
      aria-hidden="true"
    >
      {participant.name.trim().charAt(0).toUpperCase() || "?"}
    </span>
  );
}

async function changePermission(
  participant: ShareParticipant,
  key: keyof SharePermissions,
  value: boolean,
) {
  const controller = codeshareStore.getState().controller;
  if (!controller || !participant.permissions) return;
  if (key === "terminal" && value && !(await terminalWarning(participant.name)))
    return;
  await controller.setPermissions(participant.id, {
    ...participant.permissions,
    [key]: value,
  });
}

async function remove(participant: ShareParticipant) {
  const controller = codeshareStore.getState().controller;
  if (!controller) return;
  const action = await confirm({
    title: `Remove ${participant.name}?`,
    body: "Their connection closes at once. They need a new invite to join again.",
    actions: [
      { id: "remove", label: "Remove", variant: "primary" },
      { id: "cancel", label: "Cancel" },
    ],
    cancelId: "cancel",
  });
  if (action === "remove") await controller.kick(participant.id);
}

export function ParticipantList({ onJump }: { onJump?: () => void }) {
  const participants = codeshareStore((state) => state.participants);
  const role = codeshareStore((state) => state.role);
  const me = codeshareStore((state) => state.me);
  const root = codeshareStore((state) => state.root);
  return (
    <ul className={styles.participants} aria-label="Participants">
      {participants
        .filter((item) => item.connected)
        .map((item) => (
          <li
            key={item.id}
            className={styles.participant}
            data-participant={item.name}
          >
            <button
              type="button"
              className={styles.participantMain}
              disabled={!item.openFile || item.id === me?.id}
              onClick={() => {
                if (jumpToParticipant(item.id)) onJump?.();
              }}
              data-tooltip={
                item.openFile && item.id !== me?.id
                  ? `Go to ${item.name}'s cursor`
                  : undefined
              }
            >
              <Avatar participant={item} size="sm" />
              <span className={styles.participantText}>
                <span className={styles.participantName}>
                  {item.name}
                  {item.role === "owner" ? " (host)" : ""}
                  {item.id === me?.id ? " (you)" : ""}
                </span>
                <span className={styles.participantFile}>
                  {fileLabel(item.openFile, root)}
                </span>
              </span>
            </button>
            {role === "owner" && item.role === "guest" && item.permissions && (
              <div className={styles.guestControls}>
                {PERMISSIONS.map(({ key, label }) => (
                  <label key={key} className={styles.permission}>
                    <span>{label}</span>
                    <Switch
                      label={`${label} for ${item.name}`}
                      checked={item.permissions?.[key] ?? false}
                      onChange={(value) =>
                        void changePermission(item, key, value).catch(showError)
                      }
                    />
                  </label>
                ))}
                <Button
                  size="sm"
                  onClick={() => void remove(item).catch(showError)}
                >
                  Remove
                </Button>
              </div>
            )}
          </li>
        ))}
    </ul>
  );
}

function Avatars() {
  const participants = codeshareStore(
    useShallow((state) => state.participants.filter((item) => item.connected)),
  );
  const [open, setOpen] = useState(false);
  const anchor = useRef<HTMLButtonElement>(null);
  if (participants.length === 0) return null;
  return (
    <>
      <button
        ref={anchor}
        type="button"
        className={styles.avatars}
        aria-label={`Participants: ${participants.map((item) => item.name).join(", ")}`}
        aria-expanded={open}
        onClick={() => setOpen((value) => !value)}
      >
        {participants.slice(0, 4).map((item) => (
          <Avatar key={item.id} participant={item} />
        ))}
      </button>
      <Popover
        open={open}
        anchor={anchor.current}
        placement="bottom-end"
        onClose={() => setOpen(false)}
        label="Participants"
        className={styles.popover}
      >
        <h2 className={styles.heading}>Participants</h2>
        <ParticipantList onJump={() => setOpen(false)} />
      </Popover>
    </>
  );
}

export function CodeshareStatus() {
  const role = codeshareStore((state) => state.role);
  const controller = codeshareStore((state) => state.controller);
  useJoinCommand();
  if (!controller) return null;
  return (
    <div className={styles.status}>
      {role && <Avatars />}
      {controller.guest ? <GuestIndicator /> : <ShareControl />}
      {!controller.guest && <JoinDialog />}
      <ChatPanel />
    </div>
  );
}
