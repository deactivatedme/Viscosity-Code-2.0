export type Side = "top" | "bottom" | "left" | "right";
export type Align = "start" | "center" | "end";
export type Placement = Side | `${Side}-${Align}`;

export interface Box {
  left: number;
  top: number;
  width: number;
  height: number;
}

export interface Placed {
  x: number;
  y: number;
  side: Side;
  /** Space left on the chosen side, for max-height / max-width. */
  available: number;
}

const opposite: Record<Side, Side> = {
  top: "bottom",
  bottom: "top",
  left: "right",
  right: "left",
};

/**
 * Anchored placement with flip and shift: prefer the requested side, flip to the
 * opposite side when it has more room, then clamp both axes into the viewport.
 */
export function place(
  anchor: Box,
  size: { width: number; height: number },
  viewport: { width: number; height: number },
  placement: Placement = "bottom-start",
  offset = 8,
  margin = 8,
  /** Space reserved at the top of the viewport (the title bar). */
  inset = 0,
): Placed {
  const [preferred, align = "start"] = placement.split("-") as [Side, Align?];
  const vertical = preferred === "top" || preferred === "bottom";
  const room = (side: Side) =>
    ({
      top: anchor.top - offset - margin - inset,
      bottom: viewport.height - (anchor.top + anchor.height) - offset - margin,
      left: anchor.left - offset - margin,
      right: viewport.width - (anchor.left + anchor.width) - offset - margin,
    })[side];
  const extent = vertical ? size.height : size.width;
  let side = preferred;
  if (room(preferred) < extent && room(opposite[preferred]) > room(preferred))
    side = opposite[preferred];

  let x: number;
  let y: number;
  if (vertical) {
    y =
      side === "bottom"
        ? anchor.top + anchor.height + offset
        : anchor.top - offset - size.height;
    x =
      align === "start"
        ? anchor.left
        : align === "end"
          ? anchor.left + anchor.width - size.width
          : anchor.left + (anchor.width - size.width) / 2;
  } else {
    x =
      side === "right"
        ? anchor.left + anchor.width + offset
        : anchor.left - offset - size.width;
    y =
      align === "start"
        ? anchor.top
        : align === "end"
          ? anchor.top + anchor.height - size.height
          : anchor.top + (anchor.height - size.height) / 2;
  }
  const clamp = (value: number, length: number, limit: number, start = 0) =>
    Math.max(margin + start, Math.min(value, limit - margin - length));
  x = clamp(x, size.width, viewport.width);
  y = clamp(y, size.height, viewport.height, inset);
  return {
    x: Math.round(x),
    y: Math.round(y),
    side,
    available: Math.max(0, Math.floor(room(side))),
  };
}

/** Transform origin that makes the surface grow out of the anchor. */
export function origin(side: Side, placement: Placement) {
  const align = placement.split("-")[1] ?? "start";
  const cross =
    align === "center" ? "center" : align === "end" ? "right" : "left";
  return {
    top: `${cross} bottom`,
    bottom: `${cross} top`,
    left: "right center",
    right: "left center",
  }[side];
}
