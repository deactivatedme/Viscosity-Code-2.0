export function parseQuickOpen(input: string) {
  const text = input.trim();
  const match = /^(.*?):(\d+)(?::(\d+))?$/.exec(text);
  if (!match?.[1]) return { name: text };
  const line = Number(match[2]);
  const column = match[3] ? Number(match[3]) : 1;
  if (!Number.isSafeInteger(line) || !Number.isSafeInteger(column))
    return { name: text };
  return {
    name: match[1],
    line: Math.max(1, line),
    column: Math.max(1, column),
  };
}
