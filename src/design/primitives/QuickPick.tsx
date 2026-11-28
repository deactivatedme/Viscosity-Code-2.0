import { useEffect, useId, useMemo, useRef, useState } from "react";
import type { KeyboardEvent } from "react";
import { create } from "zustand";
import { ModalFrame } from "./Dialog";
import { fuzzy } from "./fuzzy";
import styles from "./overlays.module.css";

export interface PickItem<T> {
  id: string;
  label: string;
  description?: string;
  hint?: string;
  value: T;
  searchPath?: string;
  recent?: boolean;
}
interface PickPresentation {
  footer?: string;
  onlyRecentWhenEmpty?: boolean;
  queryText?(input: string): string;
}
interface PickOptions<T> extends PickPresentation {
  placeholder: string;
  items: PickItem<T>[];
  provide?(query: string): Promise<PickItem<T>[]>;
}
interface PickRequest extends PickPresentation {
  id: number;
  placeholder: string;
  items: PickItem<(query: string) => void>[];
  provide?(query: string): Promise<PickItem<(query: string) => void>[]>;
  cancel(): void;
}

let nextPickId = 0;
const picker = create<{ request: PickRequest | null }>(() => ({
  request: null,
}));
export async function pick<T>(options: PickOptions<T>): Promise<T | undefined> {
  return (await pickWithQuery(options))?.value;
}

export function pickWithQuery<T>({
  placeholder,
  items,
  provide,
  ...presentation
}: PickOptions<T>): Promise<{ value: T; query: string } | undefined> {
  return new Promise((resolve) => {
    picker.getState().request?.cancel();
    const close = (result?: { value: T; query: string }) => {
      picker.setState({ request: null });
      resolve(result);
    };
    picker.setState({
      request: {
        id: ++nextPickId,
        placeholder,
        ...presentation,
        provide:
          provide &&
          (async (query) =>
            (await provide(query)).map((item) => ({
              ...item,
              value: (input: string) =>
                close({ value: item.value, query: input }),
            }))),
        items: items.map((item) => ({
          ...item,
          value: (query: string) => close({ value: item.value, query }),
        })),
        cancel: () => close(),
      },
    });
  });
}

export function QuickPick<T>({
  placeholder,
  items,
  onSelect,
  footer,
  onlyRecentWhenEmpty,
  queryText,
  provide,
}: PickOptions<T> & { onSelect(value?: T, query?: string): void }) {
  const listId = useId();
  const [query, setQuery] = useState("");
  const [remoteItems, setRemoteItems] = useState<PickItem<T>[]>([]);
  const [error, setError] = useState<string>();
  useEffect(() => {
    if (!provide) return;
    let active = true;
    const timer = window.setTimeout(() => {
      void provide(query)
        .then((items) => {
          if (active) {
            setRemoteItems(items);
            setError(undefined);
          }
        })
        .catch((error: unknown) => {
          if (active) {
            setRemoteItems([]);
            setError(error instanceof Error ? error.message : String(error));
          }
        });
    }, 100);
    return () => {
      active = false;
      window.clearTimeout(timer);
    };
  }, [provide, query]);
  const [active, setActive] = useState(0);
  const list = useRef<HTMLDivElement>(null);
  const options = useMemo(() => {
    if (provide)
      return remoteItems.map((item) => ({ item, score: 0, indices: [] }));
    const needle = (queryText ? queryText(query) : query).trim();
    if (!needle)
      return (
        onlyRecentWhenEmpty
          ? items.filter((item) => item.recent).slice(0, 20)
          : items.slice(0, 200)
      ).map((item) => ({ item, score: 0, indices: [] }));
    return items
      .flatMap((item) => {
        const label = fuzzy(needle, item.label);
        const path = item.searchPath && fuzzy(needle, item.searchPath);
        if (label)
          return [
            {
              item,
              score: label.score + (item.searchPath ? 30 : 0),
              indices: label.indices,
            },
          ];
        return path ? [{ item, score: path.score, indices: [] }] : [];
      })
      .sort((a, b) => b.score - a.score)
      .slice(0, 200);
  }, [query, items, onlyRecentWhenEmpty, queryText, provide, remoteItems]);
  const selected = Math.min(active, options.length - 1);
  useEffect(() => {
    list.current?.children[selected]?.scrollIntoView?.({ block: "nearest" });
  }, [selected]);

  function keyboard(event: KeyboardEvent<HTMLInputElement>) {
    const page = Math.max(
      1,
      Math.floor(
        (list.current?.clientHeight ?? 0) /
          (list.current?.firstElementChild?.clientHeight || 28),
      ),
    );
    const moves = new Map([
      ["ArrowUp", selected - 1],
      ["ArrowDown", selected + 1],
      ["PageUp", selected - page],
      ["PageDown", selected + page],
      ["Home", 0],
      ["End", options.length - 1],
    ]);
    const next = moves.get(event.key);
    if (next !== undefined) {
      event.preventDefault();
      setActive(Math.max(0, Math.min(options.length - 1, next)));
    } else if (event.key === "Enter" && options[selected]) {
      event.preventDefault();
      onSelect(options[selected].item.value, query);
    }
  }

  return (
    <ModalFrame label={placeholder} quick cancel={() => onSelect()}>
      <input
        className={styles.query}
        role="combobox"
        aria-label={placeholder}
        placeholder={placeholder}
        aria-expanded="true"
        aria-controls={listId}
        aria-activedescendant={
          selected < 0 ? undefined : `${listId}-${selected}`
        }
        data-initial-focus=""
        value={query}
        onChange={(event) => {
          setQuery(event.target.value);
          setActive(0);
        }}
        onKeyDown={keyboard}
      />
      <div
        className={styles.options}
        role="listbox"
        aria-label={placeholder}
        id={listId}
        ref={list}
      >
        {options.map(({ item, indices }, index) => {
          const marks = new Set(indices);
          const label: (string | React.JSX.Element)[] = [];
          for (let i = 0; i < item.label.length; i++) {
            label.push(
              marks.has(i) ? (
                <strong key={i}>{item.label[i]}</strong>
              ) : (
                item.label[i]
              ),
            );
          }
          return (
            <div
              key={item.id}
              id={`${listId}-${index}`}
              role="option"
              aria-selected={selected === index}
              className={styles.option}
              onMouseDown={(event) => event.preventDefault()}
              onMouseMove={() => setActive(index)}
              onClick={() => onSelect(item.value, query)}
            >
              <span className={styles.label}>{label}</span>
              {item.description && (
                <span className={styles.description}>{item.description}</span>
              )}
              {item.hint && <kbd className={styles.hint}>{item.hint}</kbd>}
            </div>
          );
        })}
      </div>
      {error && <p role="alert">{error}</p>}
      {footer && <p className={styles.quickFooter}>{footer}</p>}
    </ModalFrame>
  );
}

export function QuickPickHost() {
  const request = picker((state) => state.request);
  if (!request) return null;
  return (
    <QuickPick
      key={request.id}
      {...request}
      onSelect={(value, query) =>
        value ? value(query ?? "") : request.cancel()
      }
    />
  );
}
