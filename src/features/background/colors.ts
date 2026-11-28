type RGB = [number, number, number];

export function rgb(value: string): RGB {
  const hex = /^#([a-f\d]{3}|[a-f\d]{6}|[a-f\d]{8})$/i.exec(value)?.[1];
  if (hex) {
    const digits =
      hex.length === 3
        ? hex
            .split("")
            .map((part) => part.repeat(2))
            .join("")
        : hex;
    return [0, 2, 4].map((index) =>
      Number.parseInt(digits.slice(index, index + 2), 16),
    ) as RGB;
  }
  const canvas = document.createElement("canvas");
  canvas.width = canvas.height = 1;
  const ctx = canvas.getContext("2d", { willReadFrequently: true });
  if (!ctx) return [0, 0, 0];
  ctx.fillStyle = value;
  ctx.fillRect(0, 0, 1, 1);
  const [red, green, blue] = ctx.getImageData(0, 0, 1, 1).data;
  return [red, green, blue];
}

export function alphaHex(color: string, percent: number) {
  return (
    "#" +
    [...rgb(color), Math.round((percent / 100) * 255)]
      .map((byte) => byte.toString(16).padStart(2, "0"))
      .join("")
  );
}

export function rgba(color: string, percent: number) {
  const [r, g, b] = rgb(color);
  return `rgba(${r}, ${g}, ${b}, ${percent / 100})`;
}

export function petalTints(base: string, light = false) {
  const color = rgb(base);
  return (light ? [0, 0.15, 0.35] : [0.2, 0.45, 0.7]).map(
    (mix) =>
      `rgb(${color.map((byte) => Math.round(byte + (255 - byte) * mix)).join(", ")})`,
  );
}
