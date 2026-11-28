import { useLayoutEffect, useRef, useState } from "react";
import type { KeyboardEvent, ReactNode } from "react";
import { virtualRange } from "./virtualRange";
import styles from "./virtualList.module.css";

export function VirtualList<T>({
  items,
  active,
  rowHeight,
  label,
  itemId,
  render,
  onKeyDown,
}: {
  items: readonly T[];
  active: number;
  rowHeight?: number;
  label: string;
  itemId(index: number): string;
  render(item: T, index: number): ReactNode;
  onKeyDown(event: KeyboardEvent<HTMLDivElement>): void;
}) {
  const ref = useRef<HTMLDivElement>(null);
  const [viewport, setViewport] = useState({
    height: 0,
    top: 0,
    row: rowHeight ?? 24,
  });
  useLayoutEffect(() => {
    const node = ref.current;
    if (!node) return;
    const measure = () => {
      const row =
        rowHeight ??
        (Number.parseFloat(
          getComputedStyle(node).getPropertyValue("--vc-row-h"),
        ) ||
          24);
      setViewport({ height: node.clientHeight, top: node.scrollTop, row });
    };
    const resize = new ResizeObserver(measure);
    const density = new MutationObserver(measure);
    resize.observe(node);
    density.observe(document.documentElement, {
      attributes: true,
      attributeFilter: ["data-density"],
    });
    measure();
    return () => {
      resize.disconnect();
      density.disconnect();
    };
  }, [rowHeight]);
  useLayoutEffect(() => {
    const node = ref.current;
    if (!node || active < 0) return;
    const top = active * viewport.row;
    const bottom = top + viewport.row;
    if (top < node.scrollTop) node.scrollTop = top;
    else if (bottom > node.scrollTop + node.clientHeight)
      node.scrollTop = Math.max(0, bottom - node.clientHeight);
    setViewport((previous) =>
      previous.top === node.scrollTop
        ? previous
        : { ...previous, top: node.scrollTop },
    );
  }, [active, viewport.row]);
  const { start, end } = virtualRange(
    items.length,
    viewport.row,
    viewport.top,
    viewport.height,
  );
  return (
    <div
      ref={ref}
      className={styles.list}
      role="tree"
      tabIndex={0}
      aria-label={label}
      aria-activedescendant={
        active >= start && active < end ? itemId(active) : undefined
      }
      onKeyDown={onKeyDown}
      onScroll={(event) => {
        const top = event.currentTarget.scrollTop;
        setViewport((previous) => ({ ...previous, top }));
      }}
    >
      <div
        className={styles.spacer}
        style={{ height: items.length * viewport.row }}
      >
        {items.slice(start, end).map((item, offset) => {
          const index = start + offset;
          return (
            <div
              key={itemId(index)}
              role="presentation"
              className={styles.row}
              style={{ top: index * viewport.row, height: viewport.row }}
            >
              {render(item, index)}
            </div>
          );
        })}
      </div>
    </div>
  );
}
