import { checkedShare } from "./model";
import type { ShareItem } from "./model";
export const maxCode = 64 * 1024;
export const maxJson = 512 * 1024;

class TooLarge extends Error {
  constructor() {
    super("Share code is too large.");
  }
}

function input(bytes: Uint8Array<ArrayBuffer>) {
  return new ReadableStream<Uint8Array<ArrayBuffer>>({
    start(controller) {
      controller.enqueue(bytes);
      controller.close();
    },
  });
}

async function bounded(stream: ReadableStream<Uint8Array>, limit: number) {
  const reader = stream.getReader();
  const chunks: Uint8Array[] = [];
  let size = 0;
  try {
    for (;;) {
      const item = await reader.read();
      if (item.done) break;
      size += item.value.length;
      if (size > limit) {
        await reader.cancel();
        throw new TooLarge();
      }
      chunks.push(item.value);
    }
  } finally {
    reader.releaseLock();
  }
  const bytes = new Uint8Array(size);
  let offset = 0;
  for (const chunk of chunks) {
    bytes.set(chunk, offset);
    offset += chunk.length;
  }
  return bytes;
}

function base64(bytes: Uint8Array) {
  let binary = "";
  for (let i = 0; i < bytes.length; i += 8192)
    binary += String.fromCharCode(...bytes.subarray(i, i + 8192));
  return btoa(binary)
    .replaceAll("+", "-")
    .replaceAll("/", "_")
    .replace(/=+$/, "");
}

export async function checksum(payload: string) {
  const bytes = await crypto.subtle.digest(
    "SHA-256",
    new TextEncoder().encode(payload),
  );
  return Array.from(new Uint8Array(bytes).slice(0, 5), (n) =>
    n.toString(16).padStart(2, "0"),
  ).join("");
}

export async function encodeShare(value: ShareItem) {
  const item = checkedShare(value);
  const bytes = new TextEncoder().encode(JSON.stringify({ v: 1, ...item }));
  if (bytes.length > maxJson) throw new TooLarge();
  const payload = base64(
    await bounded(
      input(bytes).pipeThrough(new CompressionStream("deflate-raw")),
      maxCode,
    ),
  );
  const code = `vc1:${item.kind}:${payload}:${await checksum(payload)}`;
  if (code.length > maxCode) throw new TooLarge();
  return code;
}

export async function decodeShare(source: string): Promise<ShareItem> {
  if (source.length > maxCode + 4096) throw new TooLarge();
  const code = source.trim();
  if (code.length > maxCode) throw new TooLarge();
  const [version, kind, payload, check, ...rest] = code.split(":");
  if (!/^vc\d+$/.test(version)) throw Error("Not a Viscosity share code.");
  if (version !== "vc1") throw Error("Unsupported share code version.");
  if (
    rest.length ||
    !payload ||
    !check ||
    !/^[a-z0-9_-]+$/i.test(payload) ||
    !/^[a-f0-9]{10}$/.test(check) ||
    (await checksum(payload)) !== check
  )
    throw Error(
      "Share code checksum mismatch. The code may be truncated or altered.",
    );
  try {
    const bytes = Uint8Array.from(
      atob(payload.replaceAll("-", "+").replaceAll("_", "/")),
      (c) => c.charCodeAt(0),
    );
    const text = new TextDecoder("utf-8", { fatal: true }).decode(
      await bounded(
        input(bytes).pipeThrough(new DecompressionStream("deflate-raw")),
        maxJson,
      ),
    );
    const value: unknown = JSON.parse(text);
    if (!value || typeof value !== "object" || !("v" in value))
      throw Error("Missing content version.");
    if (value.v !== 1) throw Error("Unsupported content version.");
    const item = checkedShare(value);
    if (item.kind !== kind) throw Error("Kind does not match the payload.");
    return item;
  } catch (error) {
    if (error instanceof TooLarge) throw error;
    if (
      error instanceof Error &&
      error.message === "Unsupported content version."
    )
      throw Error("Unsupported share code version.", { cause: error });
    throw Error(
      `Invalid share code content: ${error instanceof Error ? error.message : String(error)}`,
      { cause: error },
    );
  }
}
