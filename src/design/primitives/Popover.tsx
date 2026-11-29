import {
  useCallback,
  useEffect,
  useLayoutEffect,
  useRef,
  useState,
} from "react";
import type { CSSProperties, KeyboardEvent, ReactNode, RefObject } from "react";
import { createPortal } from "react-dom";
import { origin, place } from "./position";
import type { Placement } from "./position";
import styles from "./popover.module.css";

export type PopoverAnchor = HTMLElement | { x: number; y: number };
export type CloseReason = "escape" | "outside" | "blur" | "tab";

/** Element focused before each open surface, for returning focus. */
const openers = new WeakMap<HTMLElement, { focus(): void }>();

/**
 * Returns focus to the element that opened `surface` right away. Call it before
 * running the chosen action, so an action that moves focus (an inline rename
 * field, a dialog) keeps it.
 */
export function returnFocusFrom(surface: HTMLElement | null) {
  if (surface) openers.get(surface)?.focus();
}

/** Open popovers, innermost last. Escape and global shortcuts consult it. */
const stack: symbol[] = [];
export function popoverIsOpen() {
  return stack.length > 0;
}

/** Where a surface must render: inside an open modal dialog (top layer) or the body. */
export function overlayRoot(near?: Element | null) {
  const element =
    near ??
    (document.activeElement instanceof Element ? document.activeElement : null);
  return element?.closest("dialog[open]") ?? document.body;
}

function anchorBox(anchor: PopoverAnchor) {
  if (anchor instanceof HTMLElement) {
    const rect = anchor.getBoundingClientRect();
    return {
      left: rect.left,
      top: rect.top,
      width: rect.width,
      height: rect.height,
    };
  }
  return { left: anchor.x, top: anchor.y, width: 0, height: 0 };
}

/**
 * Positions `node` next to `anchor` and keeps it there while the page scrolls
 * or resizes. Shared by popovers and tooltips.
 */
export function useAnchoredPosition(
  node: RefObject<HTMLElement | null>,
  anchor: PopoverAnchor | null,
  placement: Placement,
  {
    matchWidth = false,
    offset,
  }: { matchWidth?: boolean; offset?: number } = {},
) {
  useLayoutEffect(() => {
    const element = node.current;
    if (!element || !anchor) return;
    const gap =
      offset ??
      (Number.parseFloat(
        getComputedStyle(element).getPropertyValue("--vc-menu-offset"),
      ) ||
        8);
    let frame = 0;
    const update = () => {
      const box = anchorBox(anchor);
      if (matchWidth) element.style.minWidth = `${Math.round(box.width)}px`;
      // Surfaces opened below the title bar never cover it.
      const bar = document.querySelector("[data-titlebar]");
      const inset =
        bar && box.top >= bar.getBoundingClientRect().bottom
          ? bar.getBoundingClientRect().bottom
          : 0;
      const placed = place(
        box,
        { width: element.offsetWidth, height: element.offsetHeight },
        { width: window.innerWidth, height: window.innerHeight },
        placement,
        gap,
        8,
        inset,
      );
      element.style.left = `${placed.x}px`;
      element.style.top = `${placed.y}px`;
      element.style.setProperty("--pop-available", `${placed.available}px`);
      element.style.transformOrigin = origin(placed.side, placement);
      element.dataset.side = placed.side;
    };
    update();
    const schedule = (event?: Event) => {
      if (event?.target instanceof Node && element.contains(event.target))
        return;
      cancelAnimationFrame(frame);
      frame = requestAnimationFrame(update);
    };
    const observer =
      typeof ResizeObserver === "function"
        ? new ResizeObserver(() => schedule())
        : undefined;
    observer?.observe(element);
    window.addEventListener("resize", schedule);
    window.addEventListener("scroll", schedule, true);
    return () => {
      cancelAnimationFrame(frame);
      observer?.disconnect();
      window.removeEventListener("resize", schedule);
      window.removeEventListener("scroll", schedule, true);
    };
  }, [node, anchor, placement, matchWidth, offset]);
}

/**
 * Keeps a surface mounted for its exit animation. Returns whether it is
 * mounted and whether it is leaving.
 */
export function usePresence(open: boolean) {
  const [mounted, setMounted] = useState(open);
  if (open && !mounted) setMounted(true);
  const done = useCallback(() => setMounted(false), []);
  useEffect(() => {
    if (open || !mounted) return;
    // Fallback for environments that skip animationend (0ms or no CSS).
    const timer = window.setTimeout(done, 200);
    return () => window.clearTimeout(timer);
  }, [open, mounted, done]);
  return { mounted: mounted || open, leaving: !open && mounted, done };
}

export interface PopoverProps {
  open: boolean;
  anchor: PopoverAnchor | null;
  placement?: Placement;
  /** Selects: at least as wide as the trigger. */
  matchWidth?: boolean;
  onClose(reason: CloseReason): void;
  children: ReactNode;
  className?: string;
  style?: CSSProperties;
  role?: string;
  label?: string;
  id?: string;
  /** Focus moved into the surface when it opens. Defaults to the surface. */
  initialFocus?: () => HTMLElement | null | undefined;
  /** Return focus to the element that was focused before opening. */
  restoreFocus?: boolean;
  onKeyDown?(event: KeyboardEvent<HTMLDivElement>): void;
  surfaceRef?: RefObject<HTMLDivElement | null>;
}

/**
 * The one popover surface: anchored placement with flip and shift, portal,
 * focus management, Escape / outside click / Tab dismissal, focus return, and
 * the shared open and close motion.
 */
export function Popover({
  open,
  anchor,
  placement = "bottom-start",
  matchWidth = false,
  onClose,
  children,
  className,
  style,
  role = "dialog",
  label,
  id,
  initialFocus,
  restoreFocus = true,
  onKeyDown,
  surfaceRef,
}: PopoverProps) {
  const { mounted, leaving, done } = usePresence(open);
  const local = useRef<HTMLDivElement>(null);
  const node = surfaceRef ?? local;
  const opener = useRef<HTMLElement | null>(null);
  const close = useRef(onClose);
  close.current = onClose;
  const focus = useRef(initialFocus);
  focus.current = initialFocus;
  const [root, setRoot] = useState<Element | null>(null);
  const restore = useRef(false);
  const mountedRef = useRef(true);
  const returnFocus = useCallback(() => {
    if (!restore.current) return;
    restore.current = false;
    if (opener.current?.isConnected)
      opener.current.focus({ preventScroll: true });
  }, []);
  // Declared before the listeners effect so its cleanup runs first on unmount.
  useLayoutEffect(() => {
    mountedRef.current = true;
    return () => {
      mountedRef.current = false;
    };
  }, []);

  useLayoutEffect(() => {
    if (!open) return;
    const element = anchor instanceof HTMLElement ? anchor : null;
    opener.current =
      document.activeElement instanceof HTMLElement
        ? document.activeElement
        : element;
    setRoot(overlayRoot(element ?? opener.current));
  }, [open, anchor]);

  useAnchoredPosition(node, open && root ? anchor : null, placement, {
    matchWidth,
  });

  useLayoutEffect(() => {
    if (!open || !root) return;
    const surface = node.current;
    if (!surface) return;
    const token = Symbol("popover");
    stack.push(token);
    openers.set(surface, {
      focus() {
        restore.current = false;
        if (opener.current?.isConnected)
          opener.current.focus({ preventScroll: true });
      },
    });
    const target = focus.current?.() ?? surface;
    target.focus({ preventScroll: true });
    const top = () => stack.at(-1) === token;
    const outside = (event: PointerEvent) => {
      if (!(event.target instanceof Node) || surface.contains(event.target))
        return;
      if (anchor instanceof HTMLElement && anchor.contains(event.target))
        return;
      if (top()) close.current("outside");
    };
    const escape = (event: globalThis.KeyboardEvent) => {
      if (event.key !== "Escape" || !top()) return;
      event.preventDefault();
      event.stopPropagation();
      close.current("escape");
    };
    const blur = () => close.current("blur");
    document.addEventListener("pointerdown", outside, true);
    document.addEventListener("keydown", escape, true);
    window.addEventListener("blur", blur);
    return () => {
      stack.splice(stack.indexOf(token), 1);
      document.removeEventListener("pointerdown", outside, true);
      document.removeEventListener("keydown", escape, true);
      window.removeEventListener("blur", blur);
      const active = document.activeElement;
      openers.delete(surface);
      restore.current =
        restoreFocus &&
        (!active ||
          active === document.body ||
          surface.contains(active) ||
          !active.isConnected);
      // Unmounting while open: nothing re-renders, so return focus now.
      if (!mountedRef.current) returnFocus();
    };
  }, [open, root, anchor, node, restoreFocus, returnFocus]);

  // Runs after React's own post-commit focus restoration, which would otherwise
  // put focus back on the item that was focused when the popover closed.
  useLayoutEffect(() => {
    if (!open) returnFocus();
  }, [open, returnFocus]);

  if (!mounted || !root) return null;
  return createPortal(
    <div
      ref={node}
      id={id}
      role={leaving ? undefined : role}
      aria-label={label}
      aria-hidden={leaving || undefined}
      inert={leaving}
      tabIndex={-1}
      className={[styles.surface, className].filter(Boolean).join(" ")}
      style={style}
      data-state={leaving ? "closed" : "open"}
      onAnimationEnd={(event) => {
        if (leaving && event.target === event.currentTarget) done();
      }}
      onKeyDown={(event) => {
        onKeyDown?.(event);
        if (event.defaultPrevented) return;
        if (event.key === "Tab") close.current("tab");
      }}
    >
      {children}
    </div>,
    root,
  );
}

/** Scroll container with top and bottom fade masks while more content is hidden. */
export function ScrollArea({
  children,
  className,
  role,
  label,
  id,
  innerRef,
  style,
  tabIndex,
  activeDescendant,
  multiselectable,
}: {
  multiselectable?: boolean;
  tabIndex?: number;
  activeDescendant?: string;
  children: ReactNode;
  className?: string;
  role?: string;
  label?: string;
  id?: string;
  innerRef?: RefObject<HTMLDivElement | null>;
  style?: CSSProperties;
}) {
  const local = useRef<HTMLDivElement>(null);
  const node = innerRef ?? local;
  const measure = useCallback(() => {
    const element = node.current;
    if (!element) return;
    element.dataset.fadeTop = String(element.scrollTop > 1);
    element.dataset.fadeBottom = String(
      element.scrollTop + element.clientHeight < element.scrollHeight - 1,
    );
  }, [node]);
  useLayoutEffect(measure);
  return (
    <div
      ref={node}
      id={id}
      role={role}
      aria-label={label}
      tabIndex={tabIndex}
      aria-activedescendant={activeDescendant}
      aria-multiselectable={multiselectable}
      className={[styles.scroll, className].filter(Boolean).join(" ")}
      style={style}
      onScroll={measure}
    >
      {children}
    </div>
  );
}
