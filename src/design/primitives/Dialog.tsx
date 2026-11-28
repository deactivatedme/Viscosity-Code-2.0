import { useLayoutEffect, useRef } from "react";
import type { KeyboardEvent, ReactNode } from "react";
import { create } from "zustand";
import { Button } from "./controls";
import styles from "./overlays.module.css";

interface DialogAction {
  id: string;
  label: string;
  variant?: "default" | "primary" | "ghost";
}
interface ConfirmOptions {
  title: string;
  body: ReactNode;
  actions: DialogAction[];
  cancelId: string;
}

interface Confirmation extends ConfirmOptions {
  id: number;
  resolve(id: string): void;
}

let nextDialogId = 0;
const dialogStore = create<{ queue: Confirmation[] }>(() => ({ queue: [] }));
export function confirm(options: ConfirmOptions): Promise<string> {
  return new Promise((resolve) =>
    dialogStore.setState(({ queue }) => ({
      queue: [...queue, { ...options, id: ++nextDialogId, resolve }],
    })),
  );
}

export function ModalFrame({
  label,
  cancel,
  children,
  quick = false,
}: {
  label: string;
  cancel(): void;
  children: ReactNode;
  quick?: boolean;
}) {
  const dialog = useRef<HTMLDialogElement>(null);
  useLayoutEffect(() => {
    const node = dialog.current;
    const previous = document.activeElement;
    if (!node) return;
    node.showModal();
    const initial =
      node.querySelector<HTMLElement>("[data-initial-focus], [autofocus]") ??
      node.querySelector<HTMLElement>("button:not(:disabled)");
    initial?.focus();
    return () => {
      node.close();
      if (previous instanceof HTMLElement && previous.isConnected)
        previous.focus();
    };
  }, []);

  function keyboard(event: KeyboardEvent<HTMLDialogElement>) {
    if (event.key === "Escape") {
      event.preventDefault();
      event.stopPropagation();
      cancel();
    }
    if (event.key !== "Tab") return;
    const elements = [
      ...event.currentTarget.querySelectorAll<HTMLElement>(
        'button:not(:disabled),input:not(:disabled),select:not(:disabled),textarea:not(:disabled),a[href],[tabindex]:not([tabindex="-1"])',
      ),
    ];
    const first = elements[0];
    const last = elements.at(-1);
    if (event.shiftKey && document.activeElement === first) {
      event.preventDefault();
      last?.focus();
    } else if (!event.shiftKey && document.activeElement === last) {
      event.preventDefault();
      first?.focus();
    }
  }

  return (
    <dialog
      ref={dialog}
      data-app-modal=""
      className={quick ? styles.quick : styles.dialog}
      role="dialog"
      aria-modal="true"
      aria-label={label}
      onCancel={(event) => {
        event.preventDefault();
        cancel();
      }}
      onKeyDown={keyboard}
    >
      {children}
    </dialog>
  );
}

export function Dialog({
  title,
  body,
  actions,
  cancelId,
  onAction,
}: ConfirmOptions & { onAction(id: string): void }) {
  return (
    <ModalFrame label={title} cancel={() => onAction(cancelId)}>
      <h2 className={styles.title}>{title}</h2>
      <div className={styles.body}>{body}</div>
      <div className={styles.actions}>
        {actions.map(({ id, label, variant }) => (
          <Button
            key={id}
            size="sm"
            variant={variant}
            data-initial-focus={id === cancelId ? "" : undefined}
            onClick={() => onAction(id)}
          >
            {label}
          </Button>
        ))}
      </div>
    </ModalFrame>
  );
}

export function DialogHost() {
  const request = dialogStore((state) => state.queue[0]);
  if (!request) return null;
  return (
    <Dialog
      key={request.id}
      {...request}
      onAction={(id) => {
        dialogStore.setState(({ queue }) => ({ queue: queue.slice(1) }));
        request.resolve(id);
      }}
    />
  );
}
