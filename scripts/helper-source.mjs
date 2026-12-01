import { createHash } from "node:crypto";
import { readFileSync } from "node:fs";
import { resolve } from "node:path";

/**
 * The Linux x86_64 `viscosityd` to bundle as the remote helper: the prebuilt file named by
 * VISCOSITY_HELPER_LINUX_X64 on any platform, otherwise one built here on Linux x86_64,
 * otherwise none. A supplied file must be an x86_64 ELF program and, when
 * VISCOSITY_HELPER_LINUX_X64_SHA256 is set, have that SHA-256.
 */
export function helperSource(env, platform, arch, read = readFileSync) {
  const supplied = env.VISCOSITY_HELPER_LINUX_X64;
  if (!supplied)
    return platform === "linux" && arch === "x64" ? { build: true } : {};
  const path = resolve(supplied);
  const bytes = read(path);
  // ELF magic, then e_machine (little-endian, offset 18) 0x3e: x86-64.
  if (
    bytes.length < 20 ||
    bytes.readUInt32BE(0) !== 0x7f454c46 ||
    bytes.readUInt16LE(18) !== 0x3e
  )
    throw new Error(`${path} is not a Linux x86_64 program`);
  const digest = createHash("sha256").update(bytes).digest("hex");
  const expected = env.VISCOSITY_HELPER_LINUX_X64_SHA256?.trim().toLowerCase();
  if (expected && expected !== digest)
    throw new Error(
      `${path} has SHA-256 ${digest}, expected ${expected}: not bundling it`,
    );
  return { path, digest };
}
