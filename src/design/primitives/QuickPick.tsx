import {
  useEffect,
  useId,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
} from "react";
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
  /** Section the item is listed under; sections keep the order of `groups`. */
  group?: string;
}
interface PickPresentation {
  footer?: string;
  groups?: readonly string[];
  /** Items shown with an empty query (defaults to every item). */
  emptyFilter?(item: PickItem<unknown>): boolean;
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
  groups,
  emptyFilter,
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
  const frame = useRef<HTMLDivElement>(null);
  const ranked = useMemo(() => {
    if (provide)
      return remoteItems.map((item) => ({ item, score: 0, indices: [] }));
    const needle = (queryText ? queryText(query) : query).trim();
    if (!needle)
      return (
        onlyRecentWhenEmpty
          ? items.filter((item) => item.recent).slice(0, 20)
          : emptyFilter
            ? items.filter(emptyFilter).slice(0, 200)
            : items.slice(0, 200)
      ).map((item) => ({ item, score: 0, indices: [] as number[] }));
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
  }, [
    query,
    items,
    onlyRecentWhenEmpty,
    queryText,
    provide,
    remoteItems,
    emptyFilter,
  ]);
  const options = useMemo(() => {
    if (!groups) return ranked;
    // With a query, the section holding the best match comes first.
    const best = new Map<string | undefined, number>();
    for (const { item, score } of ranked)
      best.set(item.group, Math.max(best.get(item.group) ?? -Infinity, score));
    const listed = query.trim()
      ? [...groups].sort(
          (a, b) => (best.get(b) ?? -Infinity) - (best.get(a) ?? -Infinity),
        )
      : groups;
    const order = (item: PickItem<T>) => {
      const at = item.group === undefined ? -1 : listed.indexOf(item.group);
      return at < 0 ? groups.length : at;
    };
    return ranked
      .map((entry, index) => ({ entry, index }))
      .sort(
        (a, b) =>
          order(a.entry.item) - order(b.entry.item) || a.index - b.index,
      )
      .map(({ entry }) => entry);
  }, [ranked, groups, query]);
  // Animate the list height instead of letting the dialog jump.
  useLayoutEffect(() => {
    const outer = frame.current;
    const inner = list.current;
    if (!outer || !inner) return;
    outer.style.height = `${inner.scrollHeight}px`;
  }, [options, error]);
  const selected = Math.min(active, options.length - 1);
  useEffect(() => {
    list.current
      ?.querySelector(`[data-index="${selected}"]`)
      ?.scrollIntoView?.({ block: "nearest" });
  }, [selected]);

  function keyboard(event: KeyboardEvent<HTMLInputElement>) {
    const page = Math.max(
      1,
      Math.floor(
        (list.current?.clientHeight ?? 0) /
          (list.current?.querySelector('[role="option"]')?.clientHeight || 36),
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
      <div className={styles.optionsFrame} ref={frame}>
        <div
          className={styles.options}
          role="listbox"
          aria-label={placeholder}
          id={listId}
          ref={list}
        >
          {options.map(({ item, indices }, index) => {
            const section =
              groups &&
              item.group &&
              item.group !== options[index - 1]?.item.group ? (
                <div
                  key={`section-${item.group}`}
                  className={styles.section}
                  role="presentation"
                >
                  {item.group}
                </div>
              ) : null;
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
            return [
              section,
              <div
                key={item.id}
                data-index={index}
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
              </div>,
            ];
          })}
          {!options.length && (query || provide) && (
            <p className={styles.noMatches}>No matching results</p>
          )}
        </div>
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
