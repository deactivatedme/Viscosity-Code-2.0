import { useEffect, useRef, useState } from "react";
import { createPortal } from "react-dom";
import { overlayRoot, useAnchoredPosition } from "./Popover";
import styles from "./popover.module.css";

/** Delay before the first tooltip; moving between adjacent triggers is instant. */
export const tooltipDelayMs = 400;
const warmMs = 300;

/** Tooltip scheduling, independent of the DOM so it can be tested. */
export class TooltipTimer {
  private shownAt = Number.NEGATIVE_INFINITY;
  private timer: ReturnType<typeof setTimeout> | undefined;
  constructor(private show: (target: HTMLElement | null) => void) {}
  enter(target: HTMLElement, now = Date.now()) {
    clearTimeout(this.timer);
    const delay = now - this.shownAt < warmMs ? 0 : tooltipDelayMs;
    if (delay === 0) this.reveal(target, now);
    else this.timer = setTimeout(() => this.reveal(target, Date.now()), delay);
  }
  leave(now = Date.now(), visible = false) {
    clearTimeout(this.timer);
    if (visible) this.shownAt = now;
    this.show(null);
  }
  cancel() {
    clearTimeout(this.timer);
    this.shownAt = Number.NEGATIVE_INFINITY;
    this.show(null);
  }
  private reveal(target: HTMLElement, now: number) {
    this.shownAt = now;
    this.show(target);
  }
}

function trigger(node: EventTarget | null) {
  return node instanceof Element
    ? node.closest<HTMLElement>("[data-tooltip]")
    : null;
}

/**
 * Renders the tooltip for any element with `data-tooltip` (and optional
 * `data-tooltip-keys`): inverted surface, 400ms delay, no arrow.
 */
export function TooltipHost() {
  const [target, setTarget] = useState<HTMLElement | null>(null);
  const node = useRef<HTMLDivElement>(null);
  const visible = useRef(false);
  visible.current = !!target;
  useEffect(() => {
    const timer = new TooltipTimer(setTarget);
    let current: HTMLElement | null = null;
    const over = (event: Event) => {
      const next = trigger(event.target);
      if (next === current) return;
      if (current) timer.leave(Date.now(), visible.current);
      current = next;
      if (next && !(next as HTMLButtonElement).disabled) timer.enter(next);
    };
    const focus = (event: FocusEvent) => {
      const next = trigger(event.target);
      if (!next || !next.matches(":focus-visible")) return;
      current = next;
      timer.enter(next);
    };
    const blur = () => {
      current = null;
      timer.leave(Date.now(), visible.current);
    };
    const dismiss = () => {
      current = null;
      timer.cancel();
    };
    document.addEventListener("pointerover", over);
    document.addEventListener("focusin", focus);
    document.addEventListener("focusout", blur);
    document.addEventListener("pointerdown", dismiss, true);
    document.addEventListener("keydown", dismiss, true);
    window.addEventListener("scroll", dismiss, true);
    window.addEventListener("blur", dismiss);
    return () => {
      timer.cancel();
      document.removeEventListener("pointerover", over);
      document.removeEventListener("focusin", focus);
      document.removeEventListener("focusout", blur);
      document.removeEventListener("pointerdown", dismiss, true);
      document.removeEventListener("keydown", dismiss, true);
      window.removeEventListener("scroll", dismiss, true);
      window.removeEventListener("blur", dismiss);
    };
  }, []);
  useAnchoredPosition(node, target, "bottom-center", { offset: 6 });
  const text = target?.dataset.tooltip;
  if (!target?.isConnected || !text) return null;
  const keys = target.dataset.tooltipKeys;
  return createPortal(
    <div ref={node} className={styles.tooltip} role="tooltip">
      {text}
      {keys && <kbd>{keys}</kbd>}
    </div>,
    overlayRoot(target),
  );
}
