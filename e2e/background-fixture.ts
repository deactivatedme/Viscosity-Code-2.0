import type { Locator, Page } from "@playwright/test";
import { deflateSync, crc32 } from "node:zlib";

function chunk(name: string, bytes: Buffer) {
  const tag = Buffer.from(name);
  const result = Buffer.alloc(12 + bytes.length);
  result.writeUInt32BE(bytes.length, 0);
  tag.copy(result, 4);
  bytes.copy(result, 8);
  result.writeUInt32BE(crc32(Buffer.concat([tag, bytes])), 8 + bytes.length);
  return result;
}

export function wallpaperPng() {
  const width = 160;
  const height = 90;
  const stride = 1 + width * 3;
  const header = Buffer.alloc(13);
  header.writeUInt32BE(width, 0);
  header.writeUInt32BE(height, 4);
  header[8] = 8;
  header[9] = 2;
  const bytes = Buffer.alloc(stride * height);
  for (let y = 0; y < height; y++) {
    for (let x = 0; x < width; x++) {
      const index = y * stride + 1 + x * 3;
      const light = Math.max(0, 1 - Math.hypot(x - 120, y - 34) / 120);
      bytes[index] = Math.round(106 + light * 116);
      bytes[index + 1] = Math.round(101 + light * 52 + 12 * Math.sin(x / 16));
      bytes[index + 2] = Math.round(154 + light * 67);
    }
  }
  return Buffer.concat([
    Buffer.from([137, 80, 78, 71, 13, 10, 26, 10]),
    chunk("IHDR", header),
    chunk("IDAT", deflateSync(bytes)),
    chunk("IEND", Buffer.alloc(0)),
  ]);
}

export async function choose(page: Page, label: string, value: string) {
  await page.getByRole("button", { name: label, exact: true }).click();
  await page
    .getByRole("listbox", { name: label })
    .getByRole("option", { name: value, exact: true })
    .click();
}

export const openSettings = async (page: Page, category: string) => {
  await page.keyboard.press("Control+Comma");
  await page
    .getByRole("navigation", { name: "Settings categories" })
    .getByRole("button", { name: category, exact: true })
    .click();
};

export const token = (page: Page, name: string) =>
  page.evaluate(
    (name) =>
      getComputedStyle(document.documentElement).getPropertyValue(name).trim(),
    name,
  );

export async function canvasSample(canvas: Locator) {
  return canvas.evaluate((node) => {
    const element = node as HTMLCanvasElement;
    const data = element
      .getContext("2d")
      ?.getImageData(0, 0, element.width, element.height).data;
    let pixels = 0;
    let checksum = 2166136261;
    if (data)
      for (let index = 3; index < data.length; index += 4) {
        if (!data[index]) continue;
        pixels++;
        checksum = Math.imul(checksum ^ index ^ data[index], 16777619);
      }
    return { pixels, checksum };
  });
}
