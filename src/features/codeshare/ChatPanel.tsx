// The Codeshare side channel: plain text between participants, kept in memory only.
import { useEffect, useRef, useState } from "react";
import { MessageSquare, X } from "lucide-react";
import { Button, IconButton } from "../../design/primitives/controls";
import { HostError } from "../../host/connection";
import { registerCommand } from "../../shell/commands";
import { codeshareStore } from "./store";
import styles from "./chat.module.css";

const LIMIT = 2000;

export function ChatPanel() {
  const role = codeshareStore((state) => state.role);
  const chat = codeshareStore((state) => state.chat);
  const me = codeshareStore((state) => state.me?.id);
  const [open, setOpen] = useState(false);
  const [seen, setSeen] = useState(0);
  const [text, setText] = useState("");
  const [error, setError] = useState<string>();
  const list = useRef<HTMLOListElement>(null);
  useEffect(
    () =>
      registerCommand({
        id: "share.chat",
        title: "Codeshare: Open Chat",
        category: "Codeshare",
        when: () => !!codeshareStore.getState().role,
        run: () => setOpen(true),
      }),
    [],
  );
  useEffect(() => {
    if (open) setSeen(chat.length);
    list.current?.scrollTo({ top: list.current.scrollHeight });
  }, [open, chat.length]);
  if (!role) return null;
  const unread = open ? 0 : chat.length - seen;
  if (!open)
    return (
      <button
        type="button"
        className={styles.toggle}
        onClick={() => setOpen(true)}
      >
        <MessageSquare size={14} aria-hidden="true" />
        Chat
        {unread > 0 && <span className={styles.unread}>{unread}</span>}
      </button>
    );
  const send = async () => {
    const value = text.trim();
    const controller = codeshareStore.getState().controller;
    if (!value || !controller) return;
    try {
      await controller.sendChat(value);
      setText("");
      setError(undefined);
    } catch (failure) {
      setError(HostError.from(failure).message);
    }
  };
  return (
    <section className={styles.panel} aria-label="Codeshare chat">
      <header>
        <h2>Chat</h2>
        <IconButton size="sm" label="Close chat" onClick={() => setOpen(false)}>
          <X size={13} />
        </IconButton>
      </header>
      <ol ref={list} className={styles.messages}>
        {chat.length === 0 && (
          <li className={styles.empty}>
            Messages stay in memory and end with the session.
          </li>
        )}
        {chat.map((message, index) => (
          <li key={`${message.at}:${index}`} data-mine={message.fromId === me}>
            <strong>{message.fromName}</strong>
            <span>{message.text}</span>
          </li>
        ))}
      </ol>
      <form
        className={styles.form}
        onSubmit={(event) => {
          event.preventDefault();
          void send();
        }}
      >
        <textarea
          aria-label="Chat message"
          value={text}
          maxLength={LIMIT}
          rows={2}
          onChange={(event) => setText(event.target.value)}
          onKeyDown={(event) => {
            if (
              event.key === "Enter" &&
              !event.shiftKey &&
              !event.nativeEvent.isComposing
            ) {
              event.preventDefault();
              void send();
            }
          }}
        />
        <div className={styles.row}>
          <small>
            {text.length}/{LIMIT}
          </small>
          <Button size="sm" type="submit" disabled={!text.trim()}>
            Send
          </Button>
        </div>
        {error && <p role="alert">{error}</p>}
      </form>
    </section>
  );
}
