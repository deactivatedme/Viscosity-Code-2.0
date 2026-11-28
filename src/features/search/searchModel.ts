import type { SearchMatch } from "../../protocol/generated/SearchMatch";
import type { SearchMatches } from "../../protocol/generated/SearchMatches";

export interface Results {
  files: SearchMatches[];
  collapsed: ReadonlySet<string>;
  count: number;
}
export type ResultRow =
  | { kind: "file"; file: SearchMatches }
  | { kind: "match"; file: SearchMatches; match: SearchMatch };
export const emptyResults = (): Results => ({
  files: [],
  collapsed: new Set(),
  count: 0,
});

export function appendMatches(results: Results, file: SearchMatches): Results {
  // Each file is emitted once per search.
  if (results.files.some((item) => item.path === file.path)) return results;
  const files = [...results.files, file].sort((a, b) =>
    a.relativePath.localeCompare(b.relativePath),
  );
  return { ...results, files, count: results.count + file.matches.length };
}
export function toggleFile(
  results: Results,
  path: string,
  expanded = results.collapsed.has(path),
): Results {
  const collapsed = new Set(results.collapsed);
  if (expanded) collapsed.delete(path);
  else collapsed.add(path);
  return { ...results, collapsed };
}
export function resultRows(results: Results): ResultRow[] {
  const rows: ResultRow[] = [];
  for (const file of results.files) {
    rows.push({ kind: "file", file });
    if (!results.collapsed.has(file.path))
      for (const match of file.matches)
        rows.push({ kind: "match", file, match });
  }
  return rows;
}
export function rowKey(row: ResultRow) {
  return row.kind === "file"
    ? row.file.path
    : `${row.file.path}:${row.match.line}:${row.match.startColumn}:${row.match.endColumn}`;
}
export function stepMatch(
  rows: ResultRow[],
  current: string | null,
  step: 1 | -1,
) {
  const start = rows.findIndex((row) => rowKey(row) === current);
  for (let distance = 1; distance <= rows.length; distance++) {
    const index =
      ((start < 0 ? (step > 0 ? -1 : 0) : start) +
        distance * step +
        rows.length) %
      rows.length;
    const row = rows[index];
    if (row?.kind === "match") return row;
  }
}
