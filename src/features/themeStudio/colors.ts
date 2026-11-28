type RGBA = [number, number, number, number];

export function components(value: string): RGBA | undefined {
  const color = value.trim();
  const hex = /^#([a-f\d]{3,4}|[a-f\d]{6}|[a-f\d]{8})$/i.exec(color)?.[1];
  if (hex) {
    const full = hex.length <= 4 ? Array.from(hex, (c) => c + c).join("") : hex;
    return [0, 2, 4, 6].map((at) =>
      at === 6 && full.length === 6
        ? 255
        : Number.parseInt(full.slice(at, at + 2), 16),
    ) as RGBA;
  }
  const rgb = /^rgba?\(([^)]+)\)$/i.exec(color)?.[1];
  if (!rgb) return;
  const parts = rgb.trim().split(/[,\s/]+/);
  if (parts.length !== 3 && parts.length !== 4) return;
  const parsed = parts.map((part, index) => {
    if (!/^(?:\d+(?:\.\d+)?|\.\d+)%?$/.test(part)) return NaN;
    return part.endsWith("%")
      ? (Number.parseFloat(part) * 255) / 100
      : Number(part) * (index === 3 ? 255 : 1);
  });
  if (parsed.some((n) => !Number.isFinite(n) || n < 0 || n > 255)) return;
  return [parsed[0], parsed[1], parsed[2], parsed[3] ?? 255];
}

export function hex(value: string, alpha = true) {
  const rgba = components(value);
  if (!rgba) return;
  return (
    "#" +
    rgba
      .slice(0, alpha && rgba[3] < 255 ? 4 : 3)
      .map((n) => Math.round(n).toString(16).padStart(2, "0"))
      .join("")
  );
}

const blend = (over: RGBA, under: RGBA): RGBA => {
  const a = over[3] / 255;
  return [
    over[0] * a + under[0] * (1 - a),
    over[1] * a + under[1] * (1 - a),
    over[2] * a + under[2] * (1 - a),
    255,
  ];
};
function luminance(rgb: RGBA) {
  return [0.2126, 0.7152, 0.0722].reduce((value, weight, index) => {
    const n = rgb[index] / 255;
    return (
      value + weight * (n <= 0.04045 ? n / 12.92 : ((n + 0.055) / 1.055) ** 2.4)
    );
  }, 0);
}
export function contrast(
  foreground: string,
  background: string,
  underlay = "#ffffff",
) {
  const fg = components(foreground),
    bg = components(background),
    base = components(underlay);
  if (!fg || !bg || !base) return;
  const surface = blend(bg, base);
  const a = luminance(blend(fg, surface)),
    b = luminance(surface);
  return (Math.max(a, b) + 0.05) / (Math.min(a, b) + 0.05);
}
