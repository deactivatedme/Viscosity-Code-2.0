import { useLayoutEffect, useRef } from "react";
import { TextInput } from "../../design/primitives/controls";
import { nameParts } from "./paths";
import type { CSSProperties } from "react";
import styles from "./explorer.module.css";

export function InlineName({
  label,
  value,
  depth,
  error,
  commit,
  cancel,
}: {
  label: string;
  value?: string;
  depth: number;
  error?: string;
  commit(name: string): Promise<void>;
  cancel(): void;
}) {
  const input = useRef<HTMLInputElement>(null);
  useLayoutEffect(() => {
    const field = input.current;
    field?.focus();
    if (value)
      field?.setSelectionRange(
        0,
        nameParts(value, label === "Rename folder").stem.length,
      );
  }, [value, label]);
  return (
    <form
      className={styles.inline}
      style={{ "--depth": depth } as CSSProperties}
      onSubmit={(event) => {
        event.preventDefault();
        if (input.current) void commit(input.current.value);
      }}
    >
      <TextInput
        ref={input}
        aria-label={label}
        defaultValue={value}
        aria-invalid={!!error}
        onBlur={cancel}
        onKeyDown={(event) => {
          if (event.key === "Escape") {
            event.preventDefault();
            event.stopPropagation();
            cancel();
          }
        }}
      />
      {error && (
        <span className={styles.inlineError} role="alert">
          {error}
        </span>
      )}
    </form>
  );
}
