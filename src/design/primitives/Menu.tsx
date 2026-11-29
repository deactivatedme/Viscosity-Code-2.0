import { useCallback, useLayoutEffect, useMemo, useRef, useState } from "react";
import type { KeyboardEvent, ReactNode } from "react";
import { Check } from "lucide-react";
import { create } from "zustand";
import { listCommands, runCommand } from "../../shell/commands";
import { shortcut } from "../../shell/keybindings";
import { Popover, popoverIsOpen, returnFocusFrom, ScrollArea } from "./Popover";
import type { PopoverAnchor } from "./Popover";
import { useTypeahead } from "./typeahead";
import styles from "./popover.module.css";

type Position = { x: number; y: number } | { anchor: HTMLElement };
export type MenuItem =
  | {
      command: string;
      label?: string;
      checked?: boolean;
      icon?: ReactNode;
      description?: string;
    }
  | { separator: true }
  | { section: string };
interface Request {
  id: number;
  position: Position;
  items: readonly MenuItem[];
}
const menus = create<{ menu: Request | null; open: boolean }>(() => ({
  menu: null,
  open: false,
}));
let sequence = 0;

export function showMenu(position: Position, items: readonly MenuItem[]) {
  menus.setState({ menu: { id: ++sequence, position, items }, open: true });
}

export function menuIsOpen() {
  return menus.getState().open || popoverIsOpen();
}

const page = 8;

function Menu({
  request,
  open,
  close,
}: {
  request: Request;
  open: boolean;
  close(): void;
}) {
  const commands = useMemo(() => listCommands(), []);
  const rows = request.items.map((item) =>
    "command" in item
      ? (commands.find(({ id }) => id === item.command) ?? null)
      : undefined,
  );
  const enabled = rows.flatMap((command, index) =>
    command && command.when?.() !== false ? [index] : [],
  );
  const [active, setActive] = useState(enabled[0]);
  const surface = useRef<HTMLDivElement>(null);
  const anchor: PopoverAnchor =
    "anchor" in request.position
      ? request.position.anchor
      : { x: request.position.x, y: request.position.y };

  const label = useCallback(
    (index: number) => {
      const entry = request.items[index];
      return "command" in entry && entry.label
        ? entry.label
        : (rows[index]?.title ?? "");
    },
    [request.items, rows],
  );
  const typeahead = useTypeahead(enabled, label);

  const focusItem = (index: number | undefined) => {
    if (index === undefined) return;
    setActive(index);
    const node = surface.current?.querySelector<HTMLElement>(
      `[data-menu-index="${index}"]`,
    );
    node?.focus({ preventScroll: true });
    node?.scrollIntoView?.({ block: "nearest" });
  };
  useLayoutEffect(() => {
    if (open) focusItem(enabled[0]);
    // Focus the first enabled item once, when the surface appears.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [open]);

  function choose(index: number) {
    const command = rows[index];
    if (!command || command.when?.() === false) return;
    returnFocusFrom(surface.current);
    close();
    void runCommand(command.id);
  }

  function keyboard(event: KeyboardEvent<HTMLDivElement>) {
    const at = enabled.indexOf(active);
    let next: number | undefined;
    if (event.key === "Enter" || event.key === " ") {
      if (event.key === " " && typeahead.pending()) {
        next = typeahead.next(at, " ");
      } else {
        event.preventDefault();
        choose(active);
        return;
      }
    } else if (event.key === "Home") next = enabled[0];
    else if (event.key === "End") next = enabled.at(-1);
    else if (event.key === "ArrowDown")
      next = enabled[Math.min(enabled.length - 1, at + 1)];
    else if (event.key === "ArrowUp") next = enabled[Math.max(0, at - 1)];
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
    focusItem(next);
  }

  return (
    <Popover
      open={open}
      anchor={anchor}
      placement="bottom-start"
      role="menu"
      label="Menu"
      surfaceRef={surface}
      onClose={close}
      onKeyDown={keyboard}
      initialFocus={() =>
        surface.current?.querySelector<HTMLElement>(
          `[data-menu-index="${enabled[0]}"]`,
        )
      }
    >
      <ScrollArea>
        {request.items.map((entry, index) => {
          if ("separator" in entry)
            return (
              <div key={index} className={styles.separator} role="separator" />
            );
          if ("section" in entry)
            return (
              <div key={index} className={styles.section} role="presentation">
                {entry.section}
              </div>
            );
          const command = rows[index];
          if (!command) return null;
          const disabled = command.when?.() === false;
          const keys = shortcut(command.id);
          return (
            <button
              key={`${command.id}-${index}`}
              type="button"
              role={
                entry.checked === undefined ? "menuitem" : "menuitemcheckbox"
              }
              aria-checked={entry.checked}
              className={styles.item}
              aria-disabled={disabled}
              disabled={disabled}
              data-active={index === active}
              data-described={!!entry.description}
              tabIndex={index === active ? 0 : -1}
              data-menu-index={index}
              onPointerMove={() => {
                if (!disabled && index !== active) focusItem(index);
              }}
              onClick={() => choose(index)}
            >
              {entry.icon && (
                <span className={styles.icon} aria-hidden="true">
                  {entry.icon}
                </span>
              )}
              <span className={styles.text}>
                <span className={styles.label}>{label(index)}</span>
                {entry.description && (
                  <span className={styles.description}>
                    {entry.description}
                  </span>
                )}
              </span>
              {(keys || entry.checked) && (
                <span className={styles.trail}>
                  {keys && <kbd className={styles.hint}>{keys}</kbd>}
                  {entry.checked && (
                    <Check className={styles.check} aria-hidden="true" />
                  )}
                </span>
              )}
            </button>
          );
        })}
      </ScrollArea>
    </Popover>
  );
}

export function MenuHost() {
  const { menu, open } = menus();
  return menu ? (
    <Menu key={menu.id} request={menu} open={open} close={closeMenu} />
  ) : null;
}
function closeMenu() {
  menus.setState({ open: false });
}
