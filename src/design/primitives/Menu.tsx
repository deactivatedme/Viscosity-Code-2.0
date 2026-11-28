import { useLayoutEffect, useRef, useState } from "react";
import type { KeyboardEvent } from "react";
import { create } from "zustand";
import { listCommands, runCommand } from "../../shell/commands";
import { shortcut } from "../../shell/keybindings";
import styles from "./menu.module.css";

type Position = { x: number; y: number } | { anchor: HTMLElement };
export type MenuItem =
  { command: string; label?: string; checked?: boolean } | { separator: true };
interface Request {
  id: number;
  position: Position;
  items: readonly MenuItem[];
  opener: HTMLElement | null;
}
const menus = create<{ menu: Request | null }>(() => ({ menu: null }));
let sequence = 0;

export function showMenu(position: Position, items: readonly MenuItem[]) {
  const focused = document.activeElement;
  menus.setState({
    menu: {
      id: ++sequence,
      position,
      items,
      opener: focused instanceof HTMLElement ? focused : null,
    },
  });
}

export function menuIsOpen() {
  return menus.getState().menu !== null;
}

function Menu({
  request,
  close,
}: {
  request: Request;
  close(restore?: boolean): void;
}) {
  const commands = listCommands();
  const items = request.items.map((item) =>
    "separator" in item ? null : commands.find(({ id }) => id === item.command),
  );
  const enabled = items.flatMap((item, index) =>
    item && item.when?.() !== false ? [index] : [],
  );
  const [active, setActive] = useState(enabled[0]);
  const element = useRef<HTMLDivElement>(null);
  const focusItem = (index: number) => {
    setActive(index);
    element.current
      ?.querySelector<HTMLElement>(`[data-menu-index="${index}"]`)
      ?.focus({ preventScroll: true });
  };

  useLayoutEffect(() => {
    const node = element.current;
    if (!node) return;
    const { position } = request;
    const rect =
      "anchor" in position ? position.anchor.getBoundingClientRect() : null;
    const x = "x" in position ? position.x : (rect?.left ?? 0);
    const y = "y" in position ? position.y : (rect?.bottom ?? 0);
    node.style.left = `${Math.max(0, Math.min(x, window.innerWidth - node.offsetWidth))}px`;
    node.style.top = `${Math.max(0, Math.min(y, window.innerHeight - node.offsetHeight))}px`;
    (node.querySelector<HTMLElement>('[tabindex="0"]') ?? node).focus({
      preventScroll: true,
    });
    const outside = (event: PointerEvent) => {
      if (event.target instanceof Node && !node.contains(event.target))
        close(true);
    };
    const blur = (event: FocusEvent) => {
      if (
        event.relatedTarget instanceof Node &&
        !node.contains(event.relatedTarget)
      )
        close(true);
    };
    const scroll = (event: Event) => {
      if (event.target instanceof Node && node.contains(event.target)) return;
      if (rect && "anchor" in position) {
        const next = position.anchor.getBoundingClientRect();
        if (
          next.left === rect.left &&
          next.top === rect.top &&
          next.right === rect.right &&
          next.bottom === rect.bottom
        )
          return;
      }
      close(true);
    };
    node.addEventListener("focusout", blur);
    document.addEventListener("pointerdown", outside, true);
    window.addEventListener("scroll", scroll, true);
    window.addEventListener("blur", dismiss);
    function dismiss() {
      close(true);
    }
    return () => {
      node.removeEventListener("focusout", blur);
      document.removeEventListener("pointerdown", outside, true);
      window.removeEventListener("scroll", scroll, true);
      window.removeEventListener("blur", dismiss);
    };
  }, [request, close]);

  function choose(index: number) {
    const command = items[index];
    if (!command || command.when?.() === false) return;
    close(true);
    void runCommand(command.id);
  }

  function keyboard(event: KeyboardEvent<HTMLDivElement>) {
    const at = enabled.indexOf(active);
    let next: number | undefined;
    if (event.key === "Escape") close(true);
    else if (event.key === "Enter" || event.key === " ") choose(active);
    else if (event.key === "Home") next = enabled[0];
    else if (event.key === "End") next = enabled.at(-1);
    else if (event.key === "ArrowDown")
      next = enabled[(at + 1) % enabled.length];
    else if (event.key === "ArrowUp")
      next = enabled[(at + enabled.length - 1) % enabled.length];
    else if (
      event.key.length === 1 &&
      !event.ctrlKey &&
      !event.metaKey &&
      !event.altKey
    ) {
      const candidates = [
        ...enabled.slice(at + 1),
        ...enabled.slice(0, at + 1),
      ];
      next = candidates.find(
        (index) =>
          items[index] &&
          label(index).toLowerCase().startsWith(event.key.toLowerCase()),
      );
    } else return;
    event.preventDefault();
    event.stopPropagation();
    if (next !== undefined) focusItem(next);
  }

  function label(index: number) {
    const entry = request.items[index];
    return "label" in entry && entry.label
      ? entry.label
      : (items[index]?.title ?? "");
  }

  return (
    <div
      ref={element}
      className={styles.menu}
      role="menu"
      tabIndex={-1}
      onKeyDown={keyboard}
    >
      {items.map((item, index) => {
        if (item === null)
          return (
            <div key={index} className={styles.separator} role="separator" />
          );
        if (!item) return null;
        const disabled = item.when?.() === false;
        const entry = request.items[index];
        const checked = "checked" in entry ? entry.checked : undefined;
        return (
          <button
            key={item.id}
            type="button"
            role={checked === undefined ? "menuitem" : "menuitemcheckbox"}
            aria-checked={checked}
            className={styles.item}
            aria-disabled={disabled}
            disabled={disabled}
            tabIndex={index === active ? 0 : -1}
            data-menu-index={index}
            onPointerMove={() => {
              if (!disabled && index !== active) focusItem(index);
            }}
            onClick={() => choose(index)}
          >
            <span>{label(index)}</span>
            {checked && <span aria-hidden="true">✓</span>}
            {shortcut(item.id) && <kbd>{shortcut(item.id)}</kbd>}
          </button>
        );
      })}
    </div>
  );
}

export function MenuHost() {
  const request = menus((state) => state.menu);
  return request ? (
    <Menu key={request.id} request={request} close={closeMenu} />
  ) : null;
}
function closeMenu(restore = true) {
  const current = menus.getState().menu;
  if (!current) return;
  menus.setState({ menu: null });
  if (restore && current.opener?.isConnected)
    current.opener.focus({ preventScroll: true });
}
