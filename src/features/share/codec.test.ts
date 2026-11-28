// @vitest-environment jsdom
import { webcrypto } from "node:crypto";
import { deflateRawSync } from "node:zlib";
import { afterAll, beforeAll, expect, it, vi } from "vitest";
import ink from "../../design/themes/ink.json";
import { parseTheme } from "../../design/theme";
import { builtinVoices } from "../voice/strings";
import { checksum, decodeShare, encodeShare, maxCode, maxJson } from "./codec";
import { bindingsReview, exportCrew, importCrew } from "./model";
import type { Item, ShareItem } from "./model";
import type { ProviderAccount } from "../../protocol/generated/ProviderAccount";

beforeAll(() => vi.stubGlobal("crypto", webcrypto));
afterAll(() => vi.unstubAllGlobals());
const crew = {
  planner: {
    adapterId: "api:unique-private-account",
    model: "custom-model",
    permissionMode: "chat-only",
    instructions: "Review the proposed plan.",
  },
  implementers: [
    {
      adapterId: "claude-code",
      model: null,
      permissionMode: "acceptEdits",
      instructions: null,
    },
  ],
  reviewer: null,
};
const records = [
  {
    id: "unique-private-account",
    provider: "openai",
    alias: "Private Alias",
    baseUrl: "https://private.example/v1",
    envVar: "OWNER_TOKEN",
  } as ProviderAccount,
];

it("round trips each kind and a three-item pack", async () => {
  const theme: Item = { kind: "theme", name: ink.name, data: parseTheme(ink) };
  const voice: Item = {
    kind: "voice",
    name: builtinVoices[0].name,
    data: builtinVoices[0],
  };
  const keybindings: Item = {
    kind: "keybindings",
    name: "Shortcuts",
    data: { "view.toggleSidebar": "Mod+Shift+B", "file.save": null },
  };
  const shareCrew: Item = {
    kind: "crew",
    name: "Planning team",
    data: exportCrew(crew, records),
  };
  for (const item of [
    theme,
    voice,
    keybindings,
    shareCrew,
    {
      kind: "pack",
      name: "Pack",
      data: { items: [theme, voice, keybindings] },
    } satisfies ShareItem,
  ]) {
    const share = await encodeShare(item);
    expect(await decodeShare(share)).toEqual(item);
  }
});

it("reports checksum damage, truncation, bad version, and oversize", async () => {
  const code = await encodeShare({
    kind: "keybindings",
    name: "Test",
    data: {},
  });
  await expect(decodeShare(code.slice(0, -1))).rejects.toThrow(
    "checksum mismatch",
  );
  await expect(
    decodeShare(code.slice(0, -1) + (code.endsWith("0") ? "1" : "0")),
  ).rejects.toThrow("checksum mismatch");
  await expect(decodeShare(code.replace(/^vc1/, "vc2"))).rejects.toThrow(
    "Unsupported",
  );
  await expect(decodeShare("junk")).rejects.toThrow(
    "Not a Viscosity share code",
  );
  await expect(decodeShare("x".repeat(maxCode + 1))).rejects.toThrow(
    "too large",
  );
  const payload = deflateRawSync(
    JSON.stringify({
      v: 1,
      kind: "voice",
      name: "Bomb",
      data: "x".repeat(maxJson + 1),
    }),
  ).toString("base64url");
  await expect(
    decodeShare(`vc1:voice:${payload}:${await checksum(payload)}`),
  ).rejects.toThrow("too large");
});

it("strips account details and leaves API roles incomplete", () => {
  const exported = exportCrew(crew, records);
  expect(exported.planner.adapter).toEqual({
    kind: "http-api",
    id: null,
    provider: "openai",
  });
  const contents = JSON.stringify(exported);
  for (const field of [
    "unique-private-account",
    "Private Alias",
    "private.example",
    "OWNER_TOKEN",
  ])
    expect(contents).not.toContain(field);
  expect(importCrew(exported, new Set(["claude-code"])).planner.adapterId).toBe(
    "",
  );
  expect(
    importCrew(exported, new Set(["claude-code"])).implementers[0].adapterId,
  ).toBe("claude-code");
  expect(() =>
    exportCrew(
      {
        ...crew,
        planner: { ...crew.planner, instructions: "Use OWNER_TOKEN." },
      },
      records,
    ),
  ).toThrow("Remove account details");
});

it("drops unknown commands and rejects large or nested packs", async () => {
  expect(
    bindingsReview(
      { known: "Ctrl+J", unknown: "Ctrl+K" },
      { known: "Ctrl+L" },
      new Set(["known"]),
    ),
  ).toEqual({ bindings: { known: "Ctrl+J" }, replaced: ["known"], dropped: 1 });
  const item = { kind: "keybindings", name: "Test", data: {} } as const;
  await expect(
    encodeShare({
      kind: "pack",
      name: "Pack",
      data: { items: Array(21).fill(item) },
    }),
  ).rejects.toThrow("1–20");
  const payload = deflateRawSync(
    JSON.stringify({
      v: 1,
      kind: "pack",
      name: "Pack",
      data: {
        items: [{ kind: "pack", name: "Nested", data: { items: [item] } }],
      },
    }),
  ).toString("base64url");
  await expect(
    decodeShare(`vc1:pack:${payload}:${await checksum(payload)}`),
  ).rejects.toThrow("another pack");
});

it("round-trips display and prose typography", async () => {
  const data = parseTheme({
    ...ink,
    typography: { display: "serif", prose: "sans" },
  });
  expect(
    await decodeShare(
      await encodeShare({ kind: "theme", name: "Serif", data }),
    ),
  ).toEqual({ kind: "theme", name: "Serif", data });
});
