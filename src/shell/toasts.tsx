import { X } from "lucide-react";
import { useEffect } from "react";
import { create } from "zustand";
import { Button, IconButton } from "../design/primitives/controls";
import { HostError } from "../host/connection";
import { registerCommand, runCommand } from "./commands";
import styles from "./shell.module.css";

type ToastKind = "error" | "info" | "attention";

interface Toast {
  id: number;
  message: string;
  kind: ToastKind;
  action?: { label: string; run(): void };
}
const toasts = create<{ items: Toast[] }>(() => ({ items: [] }));
let nextId = 1;

/** A diagnostic's cause, detail and suggested fix as one line of text. */
export function diagnosticText({
  summary,
  detail,
  suggestion,
}: {
  summary: string;
  detail: string;
  suggestion: string;
}) {
  return [detail ? `${summary}: ${detail}` : summary, suggestion]
    .map((part) => part.trim().replace(/\.$/, ""))
    .filter(Boolean)
    .join(". ")
    .concat(".");
}

/**
 * The text of a failure. A remote diagnostic is given in full, so a path that only has a
 * toast does not drop the detail and the fix.
 */
export function errorText(error: unknown) {
  const { message, details } = HostError.from(error);
  if (!details || typeof details !== "object") return message;
  const { detail, suggestion } = details as Record<string, unknown>;
  return typeof detail === "string" && typeof suggestion === "string"
    ? diagnosticText({ summary: message, detail, suggestion })
    : message;
}

export function showError(error: unknown) {
  showToast(errorText(error), { kind: "error" });
}

function dismissToast(id: number) {
  toasts.setState(({ items }) => ({
    items: items.filter((entry) => entry.id !== id),
  }));
}

export function showToast(
  message: string,
  {
    kind = "info",
    action,
  }: { kind?: ToastKind; action?: Toast["action"] } = {},
) {
  // One closed connection fails many calls at once: say it once while it is on screen.
  const shown = toasts
    .getState()
    .items.find(
      (item) =>
        !action &&
        !item.action &&
        item.kind === kind &&
        item.message === message,
    );
  if (shown) return () => dismissToast(shown.id);
  const id = nextId++;
  toasts.setState(({ items }) => ({
    items: [...items, { id, message, kind, action }],
  }));
  return () => dismissToast(id);
}

function ToastItem({ item }: { item: Toast }) {
  const command = `toast.dismiss.${item.id}`;
  useEffect(() => {
    const dispose = registerCommand({
      category: "Notifications",
      id: command,
      title: "Dismiss notification",
      hidden: true,
      run: () => dismissToast(item.id),
    });
    const act =
      item.action &&
      registerCommand({
        id: command + ".action",
        title: item.action.label,
        category: "Notifications",
        hidden: true,
        run: item.action.run,
      });
    const timer =
      item.kind === "attention"
        ? undefined
        : window.setTimeout(() => void runCommand(command), 6000);
    return () => {
      window.clearTimeout(timer);
      dispose();
      act?.();
    };
  }, [command, item.id, item.kind, item.action]);
  return (
    <div className={styles.toast} data-kind={item.kind} role="status">
      <span>{item.message}</span>
      {item.action && (
        <Button
          size="sm"
          onClick={() => {
            void runCommand(command + ".action");
            void runCommand(command);
          }}
        >
          {item.action.label}
        </Button>
      )}
      <IconButton
        label="Dismiss notification"
        size="sm"
        onClick={() => void runCommand(command)}
      >
        <X size={14} />
      </IconButton>
    </div>
  );
}

export function ToastList() {
  const items = toasts((state) => state.items);
  return (
    <div className={styles.toasts}>
      {items.map((item) => (
        <ToastItem key={item.id} item={item} />
      ))}
    </div>
  );
}
