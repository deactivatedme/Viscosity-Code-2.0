import { useRef } from "react";

const resetMs = 600;

/** Pure type-ahead: the first candidate after `from` whose label starts with `query`. */
export function typeaheadMatch(
  candidates: readonly number[],
  label: (index: number) => string,
  from: number,
  query: string,
) {
  const needle = query.toLowerCase();
  const start = Math.max(0, from);
  // A repeated single letter cycles; a longer query keeps the current match if it still fits.
  const repeat = needle.length > 1 && new Set(needle).size === 1;
  const ordered = [
    ...candidates.slice(start + (needle.length === 1 || repeat ? 1 : 0)),
    ...candidates.slice(0, start + (needle.length === 1 || repeat ? 1 : 0)),
  ];
  const text = repeat ? needle[0] : needle;
  return ordered.find((index) => label(index).toLowerCase().startsWith(text));
}

/** Accumulates typed characters for a short time, as native lists do. */
export function useTypeahead(
  candidates: readonly number[],
  label: (index: number) => string,
) {
  const buffer = useRef({ text: "", at: 0 });
  return {
    pending: () =>
      !!buffer.current.text && Date.now() - buffer.current.at < resetMs,
    next(position: number, key: string) {
      const now = Date.now();
      const text =
        now - buffer.current.at < resetMs ? buffer.current.text + key : key;
      buffer.current = { text, at: now };
      return typeaheadMatch(candidates, label, position, text);
    },
  };
}
