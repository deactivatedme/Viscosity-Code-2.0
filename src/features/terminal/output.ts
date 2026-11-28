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
