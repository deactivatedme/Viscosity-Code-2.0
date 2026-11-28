export function decodeBytes(base64: string): Uint8Array {
  const binary = atob(base64);
  return Uint8Array.from(binary, (character) => character.charCodeAt(0));
}

export function dedupeChunk(
  nextOffset: number,
  offset: number,
  bytes: Uint8Array,
) {
  const end = offset + bytes.length;
  const start = Math.max(0, nextOffset - offset);
  return {
    nextOffset: Math.max(nextOffset, end),
    bytes: bytes.subarray(start),
  };
}

// The RPC byte cap is 1 MiB. Counting four bytes per UTF-16 unit bounds UTF-8
// size without encoding the buffer on every keystroke.
export function mergeTerminalInput(previous: string, next: string) {
  if (previous.length + next.length <= 256 * 1024) return previous + next;
}
