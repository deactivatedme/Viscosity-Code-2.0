import { test } from "node:test";
import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { resolve } from "node:path";
import { helperSource } from "./helper-source.mjs";

function elf(machine) {
  const bytes = Buffer.alloc(64);
  bytes.writeUInt32BE(0x7f454c46, 0);
  bytes.writeUInt16LE(machine, 18);
  return bytes;
}
const linux = elf(0x3e);
const digest = createHash("sha256").update(linux).digest("hex");
const supplied = (extra = {}) => ({
  VISCOSITY_HELPER_LINUX_X64: "helper/viscosityd",
  ...extra,
});

test("a supplied Linux x86_64 helper is bundled on every platform", () => {
  for (const [platform, arch] of [
    ["darwin", "arm64"],
    ["win32", "x64"],
    ["linux", "x64"],
  ])
    assert.deepEqual(
      helperSource(supplied(), platform, arch, () => linux),
      { path: resolve("helper/viscosityd"), digest },
    );
});

test("without a supplied helper only Linux x86_64 builds one", () => {
  const unread = () => assert.fail("nothing to read");
  assert.deepEqual(helperSource({}, "linux", "x64", unread), { build: true });
  assert.deepEqual(helperSource({}, "darwin", "arm64", unread), {});
  assert.deepEqual(helperSource({}, "win32", "x64", unread), {});
  assert.deepEqual(helperSource({}, "linux", "arm64", unread), {});
});

test("a helper with another hash, for another platform or missing is refused", () => {
  const sha = (value) => supplied({ VISCOSITY_HELPER_LINUX_X64_SHA256: value });
  assert.equal(
    helperSource(sha(` ${digest.toUpperCase()}\n`), "win32", "x64", () => linux)
      .digest,
    digest,
  );
  assert.throws(
    () => helperSource(sha("0".repeat(64)), "win32", "x64", () => linux),
    /expected 0{64}: not bundling it/,
  );
  // AArch64, a Mach-O header and a truncated file.
  for (const bytes of [
    elf(0xb7),
    Buffer.from("cffaedfe".repeat(8), "hex"),
    Buffer.alloc(4),
  ])
    assert.throws(
      () => helperSource(supplied(), "darwin", "arm64", () => bytes),
      /is not a Linux x86_64 program/,
    );
  assert.throws(() => helperSource(supplied(), "darwin", "arm64"), /ENOENT/);
});
