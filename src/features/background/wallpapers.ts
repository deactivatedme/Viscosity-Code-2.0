import type { HostConnection } from "../../host/connection";
import { decodeBytes } from "../terminal/output";

const modules =
  import.meta.env.MODE === "distribution" &&
  import.meta.env.VITE_BUNDLE_PERSONAL_WALLPAPERS !== "1"
    ? {}
    : import.meta.glob<string>(
        "/personal-assets/backgrounds/**/*.{png,jpg,jpeg,webp,gif}",
        {
          query: "?url",
          import: "default",
        },
      );

const builtins = new Map(
  Object.entries(modules).map(([path, loader]) => [
    path.slice("/personal-assets/backgrounds/".length).replace(/\.[^.]+$/, ""),
    loader,
  ]),
);
export const builtinWallpaperKeys = [...builtins.keys()].sort();

export interface WallpaperLease {
  url: string;
  release(): void;
}

export async function loadWallpaper(
  host: HostConnection,
  ref: string,
): Promise<WallpaperLease | undefined> {
  if (ref.startsWith("builtin:")) {
    const loader = builtins.get(ref.slice(8));
    return loader ? { url: await loader(), release() {} } : undefined;
  }
  if (!ref.startsWith("user:")) return undefined;
  const { dataBase64, mime } = await host.call("backgrounds.get", {
    id: ref.slice(5),
  });
  const bytes = Uint8Array.from(decodeBytes(dataBase64));
  const url = URL.createObjectURL(new Blob([bytes], { type: mime }));
  return { url, release: () => URL.revokeObjectURL(url) };
}

export function fileAsBase64(file: File): Promise<string> {
  return new Promise((resolve, reject) => {
    const reader = new FileReader();
    reader.onload = () => {
      if (typeof reader.result !== "string") {
        reject(new Error("Could not read the image"));
        return;
      }
      resolve(reader.result.slice(reader.result.indexOf(",") + 1));
    };
    reader.onerror = () =>
      reject(reader.error ?? new Error("Could not read the image"));
    reader.readAsDataURL(file);
  });
}
