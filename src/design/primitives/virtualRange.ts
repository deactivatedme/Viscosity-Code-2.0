export function virtualRange(
  count: number,
  rowHeight: number,
  scrollTop: number,
  height: number,
  overscan = 4,
) {
  const start = Math.min(
    count,
    Math.max(0, Math.floor(scrollTop / rowHeight) - overscan),
  );
  const end = Math.max(
    start,
    Math.min(count, Math.ceil((scrollTop + height) / rowHeight) + overscan),
  );
  return { start, end };
}
