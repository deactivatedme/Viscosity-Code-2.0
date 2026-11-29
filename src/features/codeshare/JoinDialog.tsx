// Guest: join someone's Codeshare session with an invite code.
import { useEffect, useState } from "react";
import { create } from "zustand";
import { ModalFrame } from "../../design/primitives/Dialog";
import { Button, TextInput } from "../../design/primitives/controls";
import { HostError } from "../../host/connection";
import { registerCommand } from "../../shell/commands";
import { getSetting, setSetting } from "../settings/settingsStore";
import type { ShareJoined } from "../../protocol/generated/ShareJoined";
import { codeshareStore } from "./store";
import styles from "./codeshare.module.css";

/** Set by the app: switches this window to the host's session. */
export const joinActions: {
  joined?: (joined: ShareJoined, name: string) => Promise<void>;
} = {};

const dialog = create<{ open: boolean }>(() => ({ open: false }));

export function useJoinCommand() {
  useEffect(
    () =>
      registerCommand({
        id: "share.join",
        title: "Codeshare: Join a Session…",
        category: "Codeshare",
        when: () => codeshareStore.getState().role !== "guest",
        run: () => dialog.setState({ open: true }),
      }),
    [],
  );
}

export function JoinDialog() {
  const open = dialog((state) => state.open);
  const [code, setCode] = useState("");
  const [name, setName] = useState(() => getSetting("share.displayName"));
  const [waiting, setWaiting] = useState<{
    host?: string;
    fingerprint?: string;
  }>();
  const [error, setError] = useState<string>();
  const host = codeshareStore((state) => state.controller?.host);
  useEffect(() => {
    if (!host || !open) return;
    return host.on("share.guestState", (state) => {
      if (state.state === "waiting")
        setWaiting({ host: state.hostName, fingerprint: state.fingerprint });
    });
  }, [host, open]);
  if (!open) return null;
  const close = () => {
    if (waiting) void host?.call("share.leave", {}).catch(() => {});
    setWaiting(undefined);
    setError(undefined);
    dialog.setState({ open: false });
  };
  const join = async () => {
    if (!host) return;
    setError(undefined);
    setWaiting({});
    try {
      const display = name.trim();
      if (display && display !== getSetting("share.displayName"))
        void setSetting("share.displayName", display, "user").catch(() => {});
      const joined = await host.call("share.join", {
        invite: code.trim(),
        name: display,
      });
      dialog.setState({ open: false });
      setWaiting(undefined);
      setCode("");
      await joinActions.joined?.(joined, display);
    } catch (failure) {
      setWaiting(undefined);
      setError(HostError.from(failure).message);
    }
  };
  return (
    <ModalFrame label="Join a Codeshare session" cancel={close}>
      <form
        className={styles.form}
        onSubmit={(event) => {
          event.preventDefault();
          void join();
        }}
      >
        <h2 className={styles.heading}>Join a session</h2>
        {waiting ? (
          <>
            <p className={styles.note} role="status">
              Waiting for {waiting.host ?? "the host"} to accept…
            </p>
            {waiting.fingerprint && (
              <p className={styles.note}>
                Fingerprint{" "}
                <code data-fingerprint="">{waiting.fingerprint}</code>. The host
                sees the same one; compare them before they accept.
              </p>
            )}
            <div className={styles.actions}>
              <Button onClick={close}>Cancel</Button>
            </div>
          </>
        ) : (
          <>
            <p className={styles.note}>
              The host&apos;s files, terminals, and agents stay on their
              computer. You see and edit them here while the host allows it.
            </p>
            <label className={styles.field}>
              <span>Invite code</span>
              <TextInput
                value={code}
                autoFocus
                spellCheck={false}
                autoComplete="off"
                onChange={(e) => setCode(e.target.value)}
                required
              />
            </label>
            <label className={styles.field}>
              <span>Your name</span>
              <TextInput
                value={name}
                maxLength={40}
                onChange={(e) => setName(e.target.value)}
                required
              />
            </label>
            {error && (
              <p className={styles.warning} role="alert">
                {error}
              </p>
            )}
            <div className={styles.actions}>
              <Button onClick={close}>Cancel</Button>
              <Button
                variant="primary"
                type="submit"
                disabled={!code.trim() || !name.trim()}
              >
                Join
              </Button>
            </div>
          </>
        )}
      </form>
    </ModalFrame>
  );
}
