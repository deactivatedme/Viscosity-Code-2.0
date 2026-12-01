import { expect, test } from "vitest";
import { validCustomAgents } from "./acpSettings";
import { validSetting } from "./registry";

const stored = [
  {
    id: "opencode-acp",
    name: "My OpenCode",
    command: "opencode",
    args: ["acp"],
  },
  { id: "kept-agent", name: "Kept", command: "kept", args: [] },
];

test("a stored list whose ID became a built-in is kept for editing but refused on write", () => {
  expect(validSetting("agents.acp.custom", stored)).toBe(true);
  expect(validCustomAgents(stored, true)).toBe(true);
  expect(validCustomAgents(stored)).toBe(false);
  expect(validCustomAgents(stored.slice(1))).toBe(true);
});

test("duplicate and malformed entries are refused in both modes", () => {
  const twice = [stored[1], stored[1]];
  expect(validCustomAgents(twice, true)).toBe(false);
  expect(
    validCustomAgents([{ id: "x", name: "", command: "c", args: [] }], true),
  ).toBe(false);
});
