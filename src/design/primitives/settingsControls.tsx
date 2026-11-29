import { useId, useRef, useState } from "react";
import type { KeyboardEvent as ReactKeyboardEvent } from "react";
import { Check, ChevronDown } from "lucide-react";
import { Button, TextInput } from "./controls";
import { Popover, returnFocusFrom, ScrollArea } from "./Popover";
import { useTypeahead } from "./typeahead";
import menuStyles from "./popover.module.css";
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

/** Display form for lowercase option values ("comfortable" → "Comfortable"). */
export function sentenceCase(value: string) {
  return value ? value[0].toUpperCase() + value.slice(1) : value;
}

export function Select({
  label,
  value,
  options,
  disabled = false,
  format = (option) => option,
  describe,
  isDisabled,
  placeholder,
  className,
  id,
  onChange,
}: {
  label: string;
  value: string;
  options: readonly string[];
  disabled?: boolean;
  format?(option: string): string;
  /** Optional second line under an option. */
  describe?(option: string): string | undefined;
  /** Options shown but not selectable. */
  isDisabled?(option: string): boolean;
  /** Trigger text when the value is not one of the options. */
  placeholder?: string;
  className?: string;
  id?: string;
  onChange(value: string): void;
}) {
  const [open, setOpen] = useState(false);
  const [anchor, setAnchor] = useState<HTMLElement | null>(null);
  const [active, setActive] = useState(0);
  const list = useRef<HTMLDivElement>(null);
  const listId = useId();
  const enabled = options.flatMap((option, index) =>
    isDisabled?.(option) ? [] : [index],
  );
  const typeahead = useTypeahead(enabled, (index) => format(options[index]));
  const current = options.indexOf(value);
  const text =
    current >= 0
      ? format(value)
      : (placeholder ?? (value ? format(value) : ""));

  function show(target: HTMLElement) {
    setAnchor(target);
    setActive(
      current >= 0 && enabled.includes(current) ? current : (enabled[0] ?? 0),
    );
    setOpen(true);
  }
  function choose(index: number) {
    const option = options[index];
    if (option === undefined || isDisabled?.(option)) return;
    returnFocusFrom(list.current?.parentElement ?? null);
    setOpen(false);
    if (option !== value) onChange(option);
  }
  function move(index: number | undefined) {
    if (index === undefined) return;
    setActive(index);
    list.current
      ?.querySelector(`[data-index="${index}"]`)
      ?.scrollIntoView?.({ block: "nearest" });
  }
  function listKeys(event: ReactKeyboardEvent<HTMLDivElement>) {
    const at = Math.max(0, enabled.indexOf(active));
    const page = 8;
    let next: number | undefined;
    if (event.key === "Enter" || (event.key === " " && !typeahead.pending())) {
      event.preventDefault();
      choose(active);
      return;
    } else if (event.key === "ArrowDown")
      next = enabled[Math.min(enabled.length - 1, at + 1)];
    else if (event.key === "ArrowUp") next = enabled[Math.max(0, at - 1)];
    else if (event.key === "Home") next = enabled[0];
    else if (event.key === "End") next = enabled.at(-1);
    else if (event.key === "PageDown")
      next = enabled[Math.min(enabled.length - 1, at + page)];
    else if (event.key === "PageUp") next = enabled[Math.max(0, at - page)];
    else if (
      event.key.length === 1 &&
      !event.ctrlKey &&
      !event.metaKey &&
      !event.altKey
    )
      next = typeahead.next(at, event.key);
    else return;
    event.preventDefault();
    event.stopPropagation();
    move(next);
  }

  return (
    <div className={[styles.select, className].filter(Boolean).join(" ")}>
      <button
        id={id}
        type="button"
        disabled={disabled}
        className={styles.selectTrigger}
        aria-label={label}
        aria-haspopup="listbox"
        aria-expanded={open}
        aria-controls={open ? listId : undefined}
        data-placeholder={current < 0 || undefined}
        onClick={(event) => (open ? setOpen(false) : show(event.currentTarget))}
        onKeyDown={(event) => {
          if (open) return;
          if (["ArrowDown", "ArrowUp", "Enter", " "].includes(event.key)) {
            event.preventDefault();
            show(event.currentTarget);
          } else if (
            event.key.length === 1 &&
            !event.ctrlKey &&
            !event.metaKey &&
            !event.altKey
          ) {
            const next = typeahead.next(enabled.indexOf(current), event.key);
            if (next !== undefined) {
              event.preventDefault();
              choose(next);
            }
          }
        }}
      >
        <span>{text}</span>
        <ChevronDown size={14} aria-hidden="true" />
      </button>
      <Popover
        open={open}
        anchor={anchor}
        placement="bottom-start"
        matchWidth
        role="presentation"
        onClose={() => setOpen(false)}
        initialFocus={() => list.current}
        onKeyDown={listKeys}
      >
        <ScrollArea
          innerRef={list}
          role="listbox"
          label={label}
          id={listId}
          tabIndex={-1}
          activeDescendant={`${listId}-${active}`}
        >
          {options.map((option, index) => {
            const description = describe?.(option);
            const off = isDisabled?.(option) ?? false;
            return (
              <div
                key={option}
                id={`${listId}-${index}`}
                role="option"
                aria-selected={option === value}
                aria-disabled={off || undefined}
                data-index={index}
                data-active={index === active}
                data-described={!!description}
                className={menuStyles.item}
                onPointerMove={() => {
                  if (!off && index !== active) setActive(index);
                }}
                onClick={() => choose(index)}
              >
                <span className={menuStyles.text}>
                  <span className={menuStyles.label}>{format(option)}</span>
                  {description && (
                    <span className={menuStyles.description}>
                      {description}
                    </span>
                  )}
                </span>
                {option === value && (
                  <Check className={menuStyles.check} aria-hidden="true" />
                )}
              </div>
            );
          })}
        </ScrollArea>
      </Popover>
    </div>
  );
}

/** A Select that toggles several values; the list stays open while choosing. */
export function MultiSelect({
  label,
  value,
  options,
  disabled = false,
  format = (option) => option,
  empty = "None",
  onChange,
}: {
  label: string;
  value: readonly string[];
  options: readonly string[];
  disabled?: boolean;
  format?(option: string): string;
  empty?: string;
  onChange(value: string[]): void;
}) {
  const [open, setOpen] = useState(false);
  const [anchor, setAnchor] = useState<HTMLElement | null>(null);
  const [active, setActive] = useState(0);
  const list = useRef<HTMLDivElement>(null);
  const listId = useId();
  const chosen = options.filter((option) => value.includes(option));
  function toggle(index: number) {
    const option = options[index];
    if (option === undefined) return;
    onChange(
      value.includes(option)
        ? value.filter((item) => item !== option)
        : options.filter((item) => item === option || value.includes(item)),
    );
  }
  return (
    <div className={styles.select}>
      <button
        type="button"
        disabled={disabled || !options.length}
        className={styles.selectTrigger}
        aria-label={label}
        aria-haspopup="listbox"
        aria-expanded={open}
        data-placeholder={!chosen.length || undefined}
        onClick={(event) => {
          setAnchor(event.currentTarget);
          setActive(0);
          setOpen(!open);
        }}
        onKeyDown={(event) => {
          if (!open && ["ArrowDown", "Enter", " "].includes(event.key)) {
            event.preventDefault();
            setAnchor(event.currentTarget);
            setOpen(true);
          }
        }}
      >
        <span>{chosen.length ? chosen.map(format).join(", ") : empty}</span>
        <ChevronDown size={14} aria-hidden="true" />
      </button>
      <Popover
        open={open}
        anchor={anchor}
        matchWidth
        role="presentation"
        onClose={() => setOpen(false)}
        initialFocus={() => list.current}
        onKeyDown={(event) => {
          const last = options.length - 1;
          const next =
            event.key === "ArrowDown"
              ? Math.min(last, active + 1)
              : event.key === "ArrowUp"
                ? Math.max(0, active - 1)
                : event.key === "Home"
                  ? 0
                  : event.key === "End"
                    ? last
                    : undefined;
          if (next !== undefined) {
            event.preventDefault();
            setActive(next);
          } else if (event.key === "Enter" || event.key === " ") {
            event.preventDefault();
            toggle(active);
          }
        }}
      >
        <ScrollArea
          innerRef={list}
          role="listbox"
          label={label}
          id={listId}
          tabIndex={-1}
          activeDescendant={`${listId}-${active}`}
          multiselectable
        >
          {options.map((option, index) => (
            <div
              key={option}
              id={`${listId}-${index}`}
              role="option"
              aria-selected={value.includes(option)}
              data-active={index === active}
              className={menuStyles.item}
              onPointerMove={() => setActive(index)}
              onClick={() => toggle(index)}
            >
              <span className={menuStyles.text}>
                <span className={menuStyles.label}>{format(option)}</span>
              </span>
              {value.includes(option) && (
                <Check className={menuStyles.check} aria-hidden="true" />
              )}
            </div>
          ))}
        </ScrollArea>
      </Popover>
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
