import { useEffect, useRef, useState } from "react";
import { ChevronDown } from "lucide-react";
import { Button, TextInput } from "./controls";
import styles from "./settingsControls.module.css";

export function Switch({
  label,
  checked,
  onChange,
}: {
  label: string;
  checked: boolean;
  onChange(value: boolean): void;
}) {
  return (
    <button
      type="button"
      role="switch"
      aria-label={label}
      aria-checked={checked}
      className={styles.switch}
      onClick={() => onChange(!checked)}
    >
      <span />
    </button>
  );
}

export function Select({
  label,
  value,
  options,
  disabled = false,
  format = (option) => option,
  onChange,
}: {
  label: string;
  value: string;
  options: readonly string[];
  disabled?: boolean;
  format?(option: string): string;
  onChange(value: string): void;
}) {
  const [open, setOpen] = useState(false);
  const [index, setIndex] = useState(0);
  const wrapper = useRef<HTMLDivElement>(null);
  const trigger = useRef<HTMLButtonElement>(null);
  function close(restore = false) {
    setOpen(false);
    if (restore) trigger.current?.focus();
  }
  function choose(option: string) {
    onChange(option);
    close(true);
  }
  useEffect(() => {
    if (!open) return;
    wrapper.current
      ?.querySelector<HTMLElement>('[tabindex="0"][role="option"]')
      ?.focus();
    const listener = (event: PointerEvent) => {
      if (
        event.target instanceof Node &&
        !wrapper.current?.contains(event.target)
      )
        setOpen(false);
    };
    document.addEventListener("pointerdown", listener);
    return () => document.removeEventListener("pointerdown", listener);
  }, [open, index]);
  return (
    <div
      className={styles.select}
      ref={wrapper}
      onBlur={(event) => {
        if (
          event.relatedTarget instanceof Node &&
          !event.currentTarget.contains(event.relatedTarget)
        )
          close();
      }}
      onKeyDown={(event) => {
        if (event.key === "Escape" && open) {
          event.preventDefault();
          close(true);
          return;
        }
        if (event.key === "ArrowDown" || event.key === "ArrowUp") {
          event.preventDefault();
          if (!open) {
            setIndex(Math.max(0, options.indexOf(value)));
            setOpen(true);
          } else
            setIndex(
              (previous) =>
                (previous +
                  (event.key === "ArrowDown" ? 1 : -1) +
                  options.length) %
                options.length,
            );
        } else if (open && event.key === "Home") {
          event.preventDefault();
          setIndex(0);
        } else if (open && event.key === "End") {
          event.preventDefault();
          setIndex(options.length - 1);
        }
      }}
    >
      <Button
        ref={trigger}
        disabled={disabled}
        className={styles.selectTrigger}
        aria-label={label}
        aria-haspopup="listbox"
        aria-expanded={open}
        onClick={() => {
          setIndex(Math.max(0, options.indexOf(value)));
          setOpen((previous) => !previous);
        }}
      >
        <span>{format(value)}</span>
        <ChevronDown size={14} />
      </Button>
      {open && (
        <div role="listbox" aria-label={label} className={styles.options}>
          {options.map((option, at) => (
            <button
              type="button"
              key={option}
              role="option"
              aria-selected={option === value}
              tabIndex={at === index ? 0 : -1}
              onFocus={() => setIndex(at)}
              onClick={() => choose(option)}
            >
              {format(option)}
            </button>
          ))}
        </div>
      )}
    </div>
  );
}

export function NumberInput({
  label,
  value,
  min,
  max,
  integer = true,
  onChange,
  onError,
}: {
  label: string;
  value: number;
  min: number;
  max: number;
  integer?: boolean;
  onChange(value: number): void;
  onError(message?: string): void;
}) {
  const [draft, setDraft] = useState<string>();
  const step = integer ? 1 : 0.1;
  function commit(text: string) {
    const numeric = Number(text);
    if (
      !text.trim() ||
      !Number.isFinite(numeric) ||
      numeric < min ||
      numeric > max ||
      (integer && !Number.isInteger(numeric))
    ) {
      onError(
        `Enter ${integer ? "a whole number" : "a number"} between ${min} and ${max}.`,
      );
      return;
    }
    onError();
    if (numeric !== value) onChange(numeric);
    setDraft(undefined);
  }
  return (
    <TextInput
      aria-label={label}
      role="spinbutton"
      aria-valuemin={min}
      aria-valuemax={max}
      aria-valuenow={value}
      inputMode={integer ? "numeric" : "decimal"}
      value={draft ?? String(value)}
      onChange={(event) => setDraft(event.target.value)}
      onBlur={() => {
        if (draft !== undefined) commit(draft);
      }}
      onKeyDown={(event) => {
        if (event.key === "Enter") {
          event.preventDefault();
          commit(event.currentTarget.value);
        }
        if (event.key === "ArrowUp" || event.key === "ArrowDown") {
          event.preventDefault();
          const next = Math.max(
            min,
            Math.min(max, value + (event.key === "ArrowUp" ? step : -step)),
          );
          commit(String(integer ? next : Number(next.toFixed(5))));
        }
      }}
    />
  );
}

export function SegmentedControl<T extends string>({
  label,
  value,
  choices,
  onChange,
}: {
  label: string;
  value: T;
  choices: { value: T; label: string; disabled?: boolean; title?: string }[];
  onChange(value: T): void;
}) {
  return (
    <div role="group" aria-label={label} className={styles.segmented}>
      {choices.map((item) => (
        <Button
          key={item.value}
          size="sm"
          aria-pressed={value === item.value}
          disabled={item.disabled}
          title={item.title}
          onClick={() => onChange(item.value)}
        >
          {item.label}
        </Button>
      ))}
    </div>
  );
}
