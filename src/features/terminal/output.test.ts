import { expect, test } from "vitest";
import { decodeBytes, dedupeChunk } from "./output";

test("decodes raw bytes and trims overlapping output after attach", () => {
  const data = decodeBytes("AP+AYQ==");
  expect([...data]).toEqual([0, 255, 128, 97]);
  const overlap = dedupeChunk(7, 5, data);
  expect([...overlap.bytes]).toEqual([128, 97]);
  expect(overlap.nextOffset).toBe(9);
  expect(dedupeChunk(9, 5, data)).toEqual({
    nextOffset: 9,
    bytes: new Uint8Array(),
  });
  expect(dedupeChunk(9, 9, data)).toEqual({ nextOffset: 13, bytes: data });
  expect(dedupeChunk(9, 12, data)).toEqual({ nextOffset: 16, bytes: data });
});
