export const unavailable = "Unavailable";
export const quantity = (value: number | null) =>
  value === null ? unavailable : value.toLocaleString("en-US");
export const usd = (value: number | null) =>
  value === null
    ? unavailable
    : `$${value.toLocaleString("en-US", { maximumFractionDigits: 9, minimumFractionDigits: 2 })}`;
export function axis(maximum: number) {
  if (!Number.isFinite(maximum) || maximum <= 0)
    return { max: 2, ticks: [0, 1, 2] };
  const half = maximum / 2;
  const unit = 10 ** Math.floor(Math.log10(half));
  const step = ([1, 2, 5, 10].find((n) => n >= half / unit) ?? 10) * unit;
  return { max: step * 2, ticks: [0, step, step * 2] };
}
export function compact(value: number) {
  return value.toLocaleString("en-US", {
    notation: "compact",
    maximumFractionDigits: 1,
  });
}
